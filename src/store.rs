//! The store: `.mycylic/` in the working directory, laid out like git's.
//!
//! - `objects/<hash>.json`: a version's canonical bytes. Hashing a file again gives its name.
//! - `objects/<hash>.delta.json`: a version kept as only what changed since its parent (a
//!   [`Diff`], with the version's own `format`, `created` and `source`). That's how a version is
//!   kept when its parent is here, the change is at most half the size of the whole, and fewer
//!   than [`MAX_DEPTH`] deltas lead back to a whole version. Reading one rebuilds the version from
//!   that whole one and checks its hash, so a version is the same whichever way it's kept.
//! - `refs/<name>`: a version hash and a newline.
//! - `anchors/<hash>.json`: where a version was put on-chain. That is learned after hashing, so it
//!   lives beside the version, never inside it.
//! - `anchors/outside/<hex>.json`: where another tool's hash (a `sha512:` name, such as Irie's zen
//!   head) was put on-chain by `mycylic anchor`.
//! - `HEAD`: the name of the ref the last `token` or `import` run moved.
//! - `lock`: held while a run saves a version and moves a ref, so two runs at once take turns.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::diff::{Counts, Diff, Graph};
use crate::graph::{Version, is_hash};
use crate::{Context, Result, bail, canon, time};

/// At most this many deltas in a row lead back to a whole version, so reading one stays quick.
pub const MAX_DEPTH: u32 = 32;

/// How long a run waits for another to finish writing before it gives up.
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// A version kept as what changed since its parent.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Delta {
    format: String,
    parent: String,
    created: String,
    source: Value,
    /// Deltas from this one back to a whole version, this one included.
    depth: u32,
    changes: Diff,
}

/// One version as `log` and the viewer list it.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub hash: String,
    pub parent: Option<String>,
    pub created: String,
    pub source: Value,
    pub nodes: usize,
    pub edges: usize,
    /// What it changed from its parent, when this store holds the parent.
    pub changes: Option<Counts>,
}

/// The store's write lock, held until it's dropped.
pub struct Lock {
    _file: fs::File,
}

/// A version as it's kept: whole, or as what changed since its parent.
enum Kept {
    Whole(Version),
    Delta(Delta),
}

/// Anchors kept in one file, oldest first.
fn read_anchors(path: &Path) -> Result<Vec<Anchor>> {
    match fs::read(path) {
        Ok(b) => serde_json::from_slice(&b).context(|| format!("reading {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).context(|| format!("reading {}", path.display())),
    }
}

/// Adds an anchor to a file, replacing one with the same head.
fn add_to(path: &Path, a: Anchor) -> Result<()> {
    let mut all = read_anchors(path)?;
    all.retain(|x| x.head() != a.head());
    all.push(a);
    write_atomic(path, &serde_json::to_vec_pretty(&all)?)
}

/// One time a version was put on a chain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    /// The network's name, such as `base-sepolia`.
    pub network: String,
    pub chain_id: u64,
    /// `full` (the whole graph is in the calldata) or `hash-only`.
    pub mode: String,
    /// The transactions in chunk order. The last is the head: it lists the others.
    pub txs: Vec<String>,
    /// The sending address, checksummed.
    pub from: String,
    /// The block that holds the head, once it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<u64>,
    /// When this was recorded, RFC 3339 in UTC.
    pub recorded: String,
}

impl Anchor {
    /// The transaction to hand to `mycylic fetch`.
    pub fn head(&self) -> &str {
        self.txs.last().map(String::as_str).unwrap_or("")
    }
}

pub struct Store {
    root: PathBuf,
    /// The last few versions read, by hash: a run that reads a version and then saves the next one
    /// reads it once. A version never changes, so what's here never goes stale.
    recent: Mutex<Vec<(String, Version)>>,
}

/// How many versions a store keeps at hand once read.
const RECENT: usize = 3;

impl Store {
    /// The store of a working directory (it need not exist yet).
    pub fn at(dir: &Path) -> Store {
        Store {
            root: dir.join(".mycylic"),
            recent: Mutex::new(Vec::new()),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn object_path(&self, hash: &str) -> PathBuf {
        self.root.join("objects").join(format!("{hash}.json"))
    }

    fn delta_path(&self, hash: &str) -> PathBuf {
        self.root.join("objects").join(format!("{hash}.delta.json"))
    }

    /// Whether a version is kept as a delta (and not whole).
    fn is_delta(&self, hash: &str) -> bool {
        is_hash(hash) && !self.object_path(hash).is_file() && self.delta_path(hash).is_file()
    }

    /// Waits for, then takes, the store's write lock: one run at a time saves a version and moves
    /// a ref, so two at once never both follow the same parent.
    pub fn lock(&self) -> Result<Lock> {
        fs::create_dir_all(&self.root).context(|| format!("making {}", self.root.display()))?;
        let path = self.root.join("lock");
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .context(|| format!("opening {}", path.display()))?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Lock { _file: file }),
                Err(fs::TryLockError::WouldBlock) if start.elapsed() < LOCK_WAIT => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(fs::TryLockError::WouldBlock) => bail!(
                    "another mycylic run has been writing to {} for over {} s; try again",
                    self.root.display(),
                    LOCK_WAIT.as_secs()
                ),
                Err(fs::TryLockError::Error(e)) => {
                    return Err(e).context(|| format!("locking {}", path.display()));
                }
            }
        }
    }

    /// Saves a version and returns its hash. Saving the same version twice changes nothing. When
    /// its parent is here, it's kept as only what changed since that, if that's worth it.
    pub fn put(&self, v: &Version) -> Result<String> {
        v.check()?;
        let bytes = v.canonical()?;
        let hash = canon::hash_hex(&bytes);
        if self.has(&hash) {
            return Ok(hash);
        }
        match self.as_delta(v, &hash, bytes.len())? {
            Some(delta) => write_atomic(&self.delta_path(&hash), &delta)?,
            None => write_atomic(&self.object_path(&hash), &bytes)?,
        }
        Ok(hash)
    }

    /// `v` as what changed since its parent, when that's worth keeping instead of the whole: the
    /// parent is here and reads back, the deltas behind it are few, and the change is at most half
    /// the size. It's rebuilt and hashed before it's trusted, and kept whole if it doesn't come
    /// back the same.
    fn as_delta(&self, v: &Version, hash: &str, whole: usize) -> Result<Option<Vec<u8>>> {
        let Some(parent) = v.parent.as_deref().filter(|p| self.has(p)) else {
            return Ok(None);
        };
        let Ok(depth) = self.depth(parent).map(|d| d + 1) else {
            return Ok(None);
        };
        if depth > MAX_DEPTH {
            return Ok(None);
        }
        let Ok(old) = self.get(parent) else {
            return Ok(None);
        };
        let mut g = Graph::of(old);
        let delta = Delta {
            format: v.format.clone(),
            parent: parent.to_string(),
            created: v.created.clone(),
            source: v.source.clone(),
            depth,
            changes: g.diff(&Graph::of(v.clone()))?,
        };
        let bytes = canon::to_vec(&delta)?;
        if bytes.len() > whole / 2 {
            return Ok(None);
        }
        g.apply(&delta.changes)?;
        let back = g.into_version(delta.format, v.parent.clone(), delta.created, delta.source);
        Ok((back.hash()? == hash).then_some(bytes))
    }

    /// How many deltas lead from a version back to a whole one: 0 for a whole one.
    fn depth(&self, hash: &str) -> Result<u32> {
        if self.is_delta(hash) {
            Ok(self.read_delta(hash)?.depth)
        } else {
            Ok(0)
        }
    }

    fn read_delta(&self, hash: &str) -> Result<Delta> {
        let path = self.delta_path(hash);
        let bytes = fs::read(&path).context(|| format!("reading {}", path.display()))?;
        let d: Delta = serde_json::from_slice(&bytes).context(|| {
            format!(
                "{} isn't what Mycylic keeps; the store is damaged",
                path.display()
            )
        })?;
        if !is_hash(&d.parent) {
            bail!("{} names no parent; the store is damaged", path.display());
        }
        Ok(d)
    }

    /// Rebuilds a version kept as a delta: the whole version its deltas lead back to, then each
    /// change in turn. What comes out must hash to the name it's asked for.
    fn rebuild(&self, hash: &str) -> Result<(Version, Vec<u8>)> {
        let damaged = || format!("{}: the store is damaged", self.delta_path(hash).display());
        let mut deltas = Vec::new();
        let mut seen = BTreeSet::new();
        let mut at = hash.to_string();
        while !self.object_path(&at).is_file() {
            if !seen.insert(at.clone()) {
                bail!("{} leads back to itself", damaged());
            }
            if !self.delta_path(&at).is_file() {
                bail!("{} it needs {at}, which isn't here", damaged());
            }
            let d = self.read_delta(&at)?;
            at.clone_from(&d.parent);
            deltas.push(d);
        }
        // The whole version's bytes are hash-checked here, and what's rebuilt from it is checked
        // whole below, so it isn't canonicalized again on the way in.
        let base: Version = match self.at_hand(&at) {
            Some(v) => v,
            None => serde_json::from_slice(&self.bytes(&at)?).context(damaged)?,
        };
        let mut g = Graph::of(base);
        for d in deltas.iter().rev() {
            g.apply(&d.changes).context(damaged)?;
        }
        let Some(own) = deltas.into_iter().next() else {
            bail!("{hash} is kept whole, not as a delta");
        };
        let v = g.into_version(own.format, Some(own.parent), own.created, own.source);
        v.check().context(damaged)?;
        let bytes = v.canonical()?;
        if canon::hash_hex(&bytes) != hash {
            bail!("{} no longer rebuilds to its hash", damaged());
        }
        Ok((v, bytes))
    }

    /// The canonical bytes of a version, checked against its hash on the way out.
    pub fn bytes(&self, hash: &str) -> Result<Vec<u8>> {
        if !is_hash(hash) {
            bail!("{hash:?} is not a version hash");
        }
        if self.is_delta(hash) {
            return Ok(self.rebuild(hash)?.1);
        }
        let path = self.object_path(hash);
        let bytes = fs::read(&path).context(|| format!("reading {}", path.display()))?;
        if canon::hash_hex(&bytes) != hash {
            bail!(
                "{} no longer matches its hash; the store is damaged",
                path.display()
            );
        }
        Ok(bytes)
    }

    pub fn get(&self, hash: &str) -> Result<Version> {
        if let Some(v) = self.at_hand(hash) {
            return Ok(v);
        }
        let v = if self.is_delta(hash) {
            self.rebuild(hash)?.0
        } else {
            Version::from_canonical(&self.bytes(hash)?)?
        };
        if let Ok(mut recent) = self.recent.lock() {
            recent.retain(|(h, _)| h != hash);
            recent.push((hash.to_string(), v.clone()));
            let over = recent.len().saturating_sub(RECENT);
            recent.drain(..over);
        }
        Ok(v)
    }

    /// A version read earlier in this run, if it's still at hand.
    fn at_hand(&self, hash: &str) -> Option<Version> {
        let recent = self.recent.lock().ok()?;
        recent
            .iter()
            .find(|(h, _)| h == hash)
            .map(|(_, v)| v.clone())
    }

    pub fn has(&self, hash: &str) -> bool {
        is_hash(hash) && (self.object_path(hash).is_file() || self.delta_path(hash).is_file())
    }

    pub fn set_ref(&self, name: &str, hash: &str) -> Result<()> {
        check_ref_name(name)?;
        if !self.has(hash) {
            bail!("no version {hash} in this store");
        }
        write_atomic(
            &self.root.join("refs").join(name),
            format!("{hash}\n").as_bytes(),
        )
    }

    pub fn get_ref(&self, name: &str) -> Result<Option<String>> {
        check_ref_name(name)?;
        read_line(&self.root.join("refs").join(name))
    }

    /// Every ref, by name.
    pub fn refs(&self) -> Result<Vec<(String, String)>> {
        let dir = self.root.join("refs");
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir(&dir) else {
            return Ok(out);
        };
        for e in entries {
            let name = e?.file_name().to_string_lossy().into_owned();
            if check_ref_name(&name).is_ok()
                && let Some(hash) = self.get_ref(&name)?
            {
                out.push((name, hash));
            }
        }
        out.sort();
        Ok(out)
    }

    pub fn set_head(&self, name: &str) -> Result<()> {
        check_ref_name(name)?;
        write_atomic(&self.root.join("HEAD"), format!("{name}\n").as_bytes())
    }

    pub fn head(&self) -> Result<Option<String>> {
        read_line(&self.root.join("HEAD"))
    }

    /// Finds a version from a ref name, a full hash, or the start of one (`0x` and at least six
    /// hex digits). With nothing given, it is the ref in HEAD. Returns the hash and the ref name.
    pub fn resolve(&self, spec: Option<&str>) -> Result<(String, Option<String>)> {
        let spec = match spec {
            Some(s) => s.to_string(),
            None => match self.head()? {
                Some(h) => h,
                None => bail!(
                    "no graphs here yet: run `mycylic token <chain> <address>` or `mycylic import` first"
                ),
            },
        };
        if is_hash(&spec) {
            if !self.has(&spec) {
                bail!("no version {spec} in {}", self.root.display());
            }
            return Ok((spec, None));
        }
        if let Some(prefix) = spec.strip_prefix("0x") {
            let prefix = prefix.to_ascii_lowercase();
            if prefix.len() < 6 || !prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
                bail!(
                    "{spec:?} is too short to name a version: give at least 0x and six hex digits"
                );
            }
            let mut found = Vec::new();
            if let Ok(entries) = fs::read_dir(self.root.join("objects")) {
                for e in entries {
                    let name = e?.file_name().to_string_lossy().into_owned();
                    if let Some(h) = name
                        .strip_suffix(".delta.json")
                        .or_else(|| name.strip_suffix(".json"))
                        && is_hash(h)
                        && h[2..].starts_with(&prefix)
                    {
                        found.push(h.to_string());
                    }
                }
            }
            found.sort();
            found.dedup();
            return match found.len() {
                1 => Ok((found.remove(0), None)),
                0 => bail!("no version starts with {spec}"),
                n => bail!("{n} versions start with {spec}; give more digits"),
            };
        }
        match self.get_ref(&spec)? {
            Some(hash) => Ok((hash, Some(spec))),
            None => bail!("no ref {spec:?} here; `mycylic log` lists them"),
        }
    }

    /// Where a version was put on-chain, oldest first.
    pub fn anchors(&self, hash: &str) -> Result<Vec<Anchor>> {
        if !is_hash(hash) {
            bail!("{hash:?} is not a version hash");
        }
        read_anchors(&self.root.join("anchors").join(format!("{hash}.json")))
    }

    fn outside_path(&self, name: &str) -> Result<PathBuf> {
        match name.strip_prefix("sha512:") {
            Some(hex) if canon::is_digest(name) => Ok(self
                .root
                .join("anchors")
                .join("outside")
                .join(format!("{hex}.json"))),
            _ => bail!("{name:?} is not a sha512: name"),
        }
    }

    /// Where another tool's hash (a `sha512:` name) was put on-chain, oldest first.
    pub fn outside_anchors(&self, name: &str) -> Result<Vec<Anchor>> {
        read_anchors(&self.outside_path(name)?)
    }

    pub fn add_outside_anchor(&self, name: &str, a: Anchor) -> Result<()> {
        add_to(&self.outside_path(name)?, a)
    }

    pub fn add_anchor(&self, hash: &str, a: Anchor) -> Result<()> {
        if !is_hash(hash) {
            bail!("{hash:?} is not a version hash");
        }
        add_to(&self.root.join("anchors").join(format!("{hash}.json")), a)
    }

    /// A version and its ancestors, newest first: at most `limit` of them, as far back as this
    /// store holds them, each with what it changed. One walk back reads how each is kept, and one
    /// walk forward carries the graph along, so a long history is read once, not once a version.
    /// Opening a version (`get`, `bytes`) is what checks its hash.
    pub fn history(&self, hash: &str, limit: usize) -> Result<Vec<Summary>> {
        let mut kept = Vec::new();
        let mut seen = BTreeSet::new();
        let mut next = Some(hash.to_string());
        while let Some(h) = next.take() {
            if kept.len() >= limit || !self.has(&h) || !seen.insert(h.clone()) {
                break;
            }
            let k = if self.is_delta(&h) {
                Kept::Delta(self.read_delta(&h)?)
            } else {
                Kept::Whole(self.get(&h)?)
            };
            next = match &k {
                Kept::Whole(v) => v.parent.clone(),
                Kept::Delta(d) => Some(d.parent.clone()),
            };
            kept.push((h, k));
        }
        // Forward, oldest first: `before` is the graph of the version each one follows.
        let mut out = Vec::with_capacity(kept.len());
        let mut before: Option<Graph> = None;
        for (hash, k) in kept.into_iter().rev() {
            let (g, parent, created, source, changes) = match k {
                Kept::Whole(v) => {
                    let (parent, created, source) =
                        (v.parent.clone(), v.created.clone(), v.source.clone());
                    let g = Graph::of(v);
                    let old = match (before.take(), &parent) {
                        (Some(old), _) => Some(old),
                        (None, Some(p)) if self.has(p) => Some(Graph::of(self.get(p)?)),
                        _ => None,
                    };
                    let changes = match old {
                        Some(old) => Some(old.count(&old.diff(&g)?)),
                        None => None,
                    };
                    (g, parent, created, source, changes)
                }
                Kept::Delta(d) => {
                    let mut g = match before.take() {
                        Some(g) => g,
                        None => Graph::of(self.get(&d.parent)?),
                    };
                    let changes = Some(g.count(&d.changes));
                    g.apply(&d.changes).context(|| {
                        format!("{}: the store is damaged", self.delta_path(&hash).display())
                    })?;
                    (g, Some(d.parent), d.created, d.source, changes)
                }
            };
            out.push(Summary {
                hash,
                parent,
                created,
                source,
                nodes: g.nodes.len(),
                edges: g.edges.len(),
                changes,
            });
            before = Some(g);
        }
        out.reverse();
        Ok(out)
    }
}

/// A ref name: lower case letters, digits, `.`, `_` and `-`, starting with a letter or digit, and
/// not starting with `0x`, which names hashes.
pub fn check_ref_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
        && !name.starts_with("0x");
    if !ok {
        bail!(
            "{name:?} can't be a ref name: use lower-case letters, digits, '.', '_' and '-' (at most 64)"
        );
    }
    Ok(())
}

/// The ref a token's graph goes to unless `--name` says otherwise: `eth-uni`.
pub fn default_ref(chain: &str, symbol: &str, address: &str) -> String {
    let mut s = String::new();
    for c in symbol.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            s.push(c);
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    let s = s.trim_matches('-');
    let tail = if s.is_empty() || s.starts_with("0x") {
        address.trim_start_matches("0x").chars().take(8).collect()
    } else {
        s.chars().take(40).collect::<String>()
    };
    format!("{chain}-{tail}")
}

fn read_line(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s.trim().to_string()).filter(|s| !s.is_empty())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).context(|| format!("reading {}", path.display())),
    }
}

/// Writes a file whole or not at all: a temporary file beside it, then a rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .context(|| format!("{} has no folder", path.display()))?;
    fs::create_dir_all(dir).context(|| format!("making {}", dir.display()))?;
    let tmp = dir.join(format!(
        ".{}.{}-{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id(),
        time::now_secs()
    ));
    let mut f = fs::File::create(&tmp).context(|| format!("writing {}", tmp.display()))?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, path).context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::FORMAT;
    use serde_json::json;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> TempDir {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let p =
                std::env::temp_dir().join(format!("mycylic-{tag}-{}-{nanos}", std::process::id()));
            fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn version(parent: Option<String>, n: u64) -> Version {
        Version {
            format: FORMAT.into(),
            parent,
            created: time::rfc3339(1_700_000_000 + n as i64),
            source: json!({"n": n}),
            nodes: vec![],
            edges: vec![],
        }
    }

    #[test]
    fn objects_refs_and_history() {
        let dir = TempDir::new("store");
        let s = Store::at(&dir.0);
        let a = s.put(&version(None, 1)).unwrap();
        assert_eq!(
            s.put(&version(None, 1)).unwrap(),
            a,
            "saving twice is a no-op"
        );
        let b = s.put(&version(Some(a.clone()), 2)).unwrap();
        s.set_ref("eth-uni", &b).unwrap();
        s.set_head("eth-uni").unwrap();

        assert_eq!(
            s.resolve(None).unwrap(),
            (b.clone(), Some("eth-uni".into()))
        );
        assert_eq!(s.resolve(Some("eth-uni")).unwrap().0, b);
        assert_eq!(s.resolve(Some(&a)).unwrap().0, a);
        assert_eq!(s.resolve(Some(&a[..10])).unwrap().0, a);
        assert!(s.resolve(Some("0x12")).is_err());
        // A stray file in objects/ is skipped, not sliced.
        fs::write(s.root().join("objects").join("x.json"), b"{}").unwrap();
        assert_eq!(s.resolve(Some(&a[..10])).unwrap().0, a);
        assert!(s.resolve(Some("nope")).is_err());

        let h: Vec<String> = s
            .history(&b, usize::MAX)
            .unwrap()
            .into_iter()
            .map(|x| x.hash)
            .collect();
        assert_eq!(h, [b.clone(), a.clone()]);
        assert_eq!(s.history(&b, 1).unwrap().len(), 1);
        assert_eq!(s.refs().unwrap(), [("eth-uni".to_string(), b.clone())]);
    }

    #[test]
    fn damaged_objects_are_caught() {
        let dir = TempDir::new("damage");
        let s = Store::at(&dir.0);
        let a = s.put(&version(None, 1)).unwrap();
        fs::write(s.object_path(&a), b"{}").unwrap();
        assert!(s.get(&a).unwrap_err().to_string().contains("damaged"));
    }

    #[test]
    fn anchors_live_beside_versions() {
        let dir = TempDir::new("anchors");
        let s = Store::at(&dir.0);
        let a = s.put(&version(None, 1)).unwrap();
        let before = s.bytes(&a).unwrap();
        let anchor = Anchor {
            network: "base-sepolia".into(),
            chain_id: 84_532,
            mode: "full".into(),
            txs: vec![format!("0x{:064x}", 1)],
            from: "0x0000000000000000000000000000000000000001".into(),
            block: Some(7),
            recorded: "2026-11-21T00:00:00Z".into(),
        };
        s.add_anchor(&a, anchor.clone()).unwrap();
        s.add_anchor(&a, anchor.clone()).unwrap();
        assert_eq!(s.anchors(&a).unwrap(), std::slice::from_ref(&anchor));

        // Another tool's hash keeps its own list, apart from the versions.
        let outside = canon::digest(b"zen");
        let o = Anchor {
            mode: "outside".into(),
            ..anchor.clone()
        };
        assert!(s.outside_anchors(&outside).unwrap().is_empty());
        s.add_outside_anchor(&outside, o.clone()).unwrap();
        assert_eq!(s.outside_anchors(&outside).unwrap(), [o]);
        assert!(s.add_outside_anchor("sha512:12", anchor.clone()).is_err());
        assert!(
            s.outside_anchors(&a).is_err(),
            "a version hash is not a sha512: name"
        );
        assert_eq!(s.anchors(&a).unwrap(), [anchor]);
        assert_eq!(
            s.bytes(&a).unwrap(),
            before,
            "the version itself never changes"
        );
    }

    /// Made up: a grove of `n` trees in a row, each tied to the next.
    fn grove(parent: Option<String>, n: usize, at: i64) -> Version {
        use crate::graph::{Edge, EdgeKind, Kind, Node};
        let tree = |i: usize| Node {
            id: format!("tree-{i:03}"),
            kind: Kind::Item,
            label: format!("Tree {i}"),
            balance: None,
            share: None,
            tags: Vec::new(),
            versions: Vec::new(),
            kept: None,
            settings: None,
            metadata: Some(json!({"kind": "tree", "height_m": 2.5 + i as f64 / 4.0})),
        };
        let tie = |i: usize| Edge {
            from: format!("tree-{i:03}"),
            to: format!("tree-{:03}", i + 1),
            kind: EdgeKind::Link,
            count: None,
            total: None,
            first: None,
            last: None,
            steps: Vec::new(),
            relation: Some("next to".into()),
            label: None,
            metadata: Some(json!({"m": i})),
        };
        Version {
            format: FORMAT.into(),
            parent,
            created: time::rfc3339(1_764_838_800 + at),
            source: json!({"kind": "jgf", "title": "A grove, made up"}),
            nodes: (0..n).map(tree).collect(),
            edges: (0..n.saturating_sub(1)).map(tie).collect(),
        }
    }

    #[test]
    fn a_version_whose_parent_is_here_is_kept_as_only_what_changed() {
        let dir = TempDir::new("delta");
        let s = Store::at(&dir.0);
        let a = s.put(&grove(None, 60, 0)).unwrap();
        assert!(s.object_path(&a).is_file(), "the first is whole");
        let b_v = grove(Some(a.clone()), 61, 60);
        let b = s.put(&b_v).unwrap();
        assert!(s.delta_path(&b).is_file() && !s.object_path(&b).exists());
        let kept = fs::metadata(s.delta_path(&b)).unwrap().len() as usize;
        assert!(kept * 10 < b_v.canonical().unwrap().len(), "{kept} bytes");
        assert_eq!(s.put(&b_v).unwrap(), b, "saving twice is a no-op");

        // Read back, it's the version itself: the same bytes, hash and graph.
        assert_eq!(s.bytes(&b).unwrap(), b_v.canonical().unwrap());
        assert_eq!(
            s.get(&b).unwrap().canonical().unwrap(),
            b_v.canonical().unwrap()
        );
        assert!(s.has(&b));
        assert_eq!(s.resolve(Some(&b[..12])).unwrap().0, b);
        s.set_ref("grove", &b).unwrap();

        let h = s.history(&b, usize::MAX).unwrap();
        assert_eq!(
            h.iter()
                .map(|x| (x.hash.as_str(), x.nodes, x.edges))
                .collect::<Vec<_>>(),
            [(b.as_str(), 61, 60), (a.as_str(), 60, 59)]
        );
        assert_eq!(
            h[0].changes.unwrap().to_string(),
            "1 node added; 1 edge added"
        );
        assert_eq!(h[1].changes, None, "the first has no parent");
        assert_eq!(h[0].parent.as_deref(), Some(a.as_str()));
    }

    #[test]
    fn a_long_run_of_deltas_or_a_big_change_is_kept_whole() {
        let dir = TempDir::new("whole");
        let s = Store::at(&dir.0);
        let mut hashes = vec![s.put(&grove(None, 40, 0)).unwrap()];
        for i in 1..=(MAX_DEPTH as usize + 2) {
            let v = grove(Some(hashes[i - 1].clone()), 40 + i, i as i64);
            hashes.push(s.put(&v).unwrap());
        }
        let whole: Vec<usize> = (0..hashes.len())
            .filter(|&i| s.object_path(&hashes[i]).is_file())
            .collect();
        let past = MAX_DEPTH as usize + 1;
        assert_eq!(
            whole,
            [0, past],
            "past {MAX_DEPTH} deltas, one is kept whole"
        );
        assert_eq!(s.depth(&hashes[MAX_DEPTH as usize]).unwrap(), MAX_DEPTH);
        assert_eq!(s.depth(&hashes[past + 1]).unwrap(), 1);
        let newest = hashes.last().unwrap();
        assert_eq!(s.get(newest).unwrap().nodes.len(), 40 + past + 1);

        // One walk lists them all, each with what it changed, across the whole one in the middle.
        let h = s.history(newest, usize::MAX).unwrap();
        assert_eq!(h.len(), hashes.len());
        assert!(
            h[..h.len() - 1]
                .iter()
                .all(|x| x.changes.unwrap().to_string() == "1 node added; 1 edge added"),
            "{h:?}"
        );
        let few = s.history(newest, 3).unwrap();
        assert_eq!(few.len(), 3);
        assert_eq!(few, h[..3]);

        // A version that changes most of the graph is kept whole, and so is one whose parent isn't here.
        let mut other = grove(Some(newest.clone()), 10, 99);
        other.source = json!({"kind": "jgf", "title": "Another grove"});
        let o = s.put(&other).unwrap();
        assert!(s.object_path(&o).is_file());
        assert_eq!(
            s.history(&o, 1).unwrap()[0].changes.unwrap().nodes_removed,
            40 + past + 1 - 10
        );
        let stray = grove(Some(format!("0x{}", "ab".repeat(64))), 5, 0);
        let st = s.put(&stray).unwrap();
        assert!(s.object_path(&st).is_file());
    }

    #[test]
    fn a_damaged_delta_is_caught() {
        let dir = TempDir::new("delta-damage");
        let s = Store::at(&dir.0);
        let a = s.put(&grove(None, 30, 0)).unwrap();
        let b = s.put(&grove(Some(a.clone()), 31, 1)).unwrap();
        let c = s.put(&grove(Some(b.clone()), 32, 2)).unwrap();
        assert!(s.is_delta(&c));
        let good = fs::read(s.delta_path(&b)).unwrap();
        // Each read below is a new run's: a store keeps what it read at hand for its own run.
        let fresh = || Store::at(&dir.0);

        // A changed label in what a delta puts: it no longer rebuilds to its hash.
        let text = String::from_utf8(good.clone()).unwrap();
        fs::write(s.delta_path(&b), text.replace("Tree 30", "Tree 99")).unwrap();
        let e = fresh().get(&b).unwrap_err().to_string();
        assert!(e.contains("no longer rebuilds"), "{e}");
        assert!(fresh().bytes(&c).is_err(), "nor does what follows it");
        fs::write(s.delta_path(&b), b"{}").unwrap();
        assert!(fresh().get(&b).unwrap_err().to_string().contains("damaged"));
        fs::write(s.delta_path(&b), &good).unwrap();
        assert_eq!(fresh().get(&c).unwrap().nodes.len(), 32);

        // Its whole version gone: the deltas after it can't be read, and what follows is kept whole.
        fs::remove_file(s.object_path(&a)).unwrap();
        let e = fresh().get(&c).unwrap_err().to_string();
        assert!(e.contains("isn't here") && e.contains(&a), "{e}");
        let s = fresh();
        let d = s.put(&grove(Some(c.clone()), 33, 3)).unwrap();
        assert!(s.object_path(&d).is_file());
        assert_eq!(fresh().get(&d).unwrap().nodes.len(), 33);
    }

    #[test]
    fn a_version_read_once_is_at_hand() {
        let dir = TempDir::new("at-hand");
        let s = Store::at(&dir.0);
        let a = s.put(&grove(None, 30, 0)).unwrap();
        let b = s.put(&grove(Some(a.clone()), 31, 1)).unwrap();
        let v = s.get(&b).unwrap();
        fs::remove_file(s.delta_path(&b)).unwrap();
        assert_eq!(
            s.get(&b).unwrap(),
            v,
            "read once, at hand for the rest of the run"
        );
        assert!(
            Store::at(&dir.0).get(&b).is_err(),
            "a new run reads the files"
        );
    }

    #[test]
    fn one_writer_at_a_time() {
        let dir = TempDir::new("lock");
        let s = Store::at(&dir.0);
        let first = s.lock().unwrap();
        let root = dir.0.clone();
        let started = Instant::now();
        let waiter = std::thread::spawn(move || {
            let _second = Store::at(&root).lock().unwrap();
            started.elapsed()
        });
        std::thread::sleep(Duration::from_millis(300));
        drop(first);
        let waited = waiter.join().unwrap();
        assert!(waited >= Duration::from_millis(250), "{waited:?}");
        drop(s.lock().unwrap());
    }

    #[test]
    fn ref_names() {
        for good in ["eth-uni", "base-usdc", "a", "m4.markets_tree"] {
            assert!(check_ref_name(good).is_ok(), "{good}");
        }
        for bad in ["", "Eth", "../x", "a/b", "-a", "0xabc", &"a".repeat(65)] {
            assert!(check_ref_name(bad).is_err(), "{bad}");
        }
        assert_eq!(default_ref("eth", "UNI", "0x1f98"), "eth-uni");
        assert_eq!(default_ref("base", "USDC.e", "0x1f98"), "base-usdc-e");
        assert_eq!(default_ref("eth", "💩", "0x1f9840a8ff"), "eth-1f9840a8");
        assert_eq!(default_ref("eth", "0xBTC", "0xb6ed7644"), "eth-b6ed7644");
    }
}
