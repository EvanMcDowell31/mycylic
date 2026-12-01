//! The store: `.mycylic/` in the working directory, laid out like git's.
//!
//! - `objects/<hash>.json`: a version's canonical bytes. Hashing a file again gives its name.
//! - `refs/<name>`: a version hash and a newline.
//! - `anchors/<hash>.json`: where a version was put on-chain. That is learned after hashing, so it
//!   lives beside the version, never inside it.
//! - `anchors/outside/<hex>.json`: where another tool's hash (a `sha512:` name, such as Irie's zen
//!   head) was put on-chain by `mycylic anchor`.
//! - `HEAD`: the name of the ref the last `token` or `import` run moved.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::graph::{Version, is_hash};
use crate::{Context, Result, bail, canon, time};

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
}

impl Store {
    /// The store of a working directory (it need not exist yet).
    pub fn at(dir: &Path) -> Store {
        Store {
            root: dir.join(".mycylic"),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn object_path(&self, hash: &str) -> PathBuf {
        self.root.join("objects").join(format!("{hash}.json"))
    }

    /// Saves a version and returns its hash. Saving the same version twice changes nothing.
    pub fn put(&self, v: &Version) -> Result<String> {
        v.check()?;
        let bytes = v.canonical()?;
        let hash = canon::hash_hex(&bytes);
        let path = self.object_path(&hash);
        if !path.exists() {
            write_atomic(&path, &bytes)?;
        }
        Ok(hash)
    }

    /// The canonical bytes of a version, checked against its hash on the way out.
    pub fn bytes(&self, hash: &str) -> Result<Vec<u8>> {
        if !is_hash(hash) {
            bail!("{hash:?} is not a version hash");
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
        Version::from_canonical(&self.bytes(hash)?)
    }

    pub fn has(&self, hash: &str) -> bool {
        is_hash(hash) && self.object_path(hash).is_file()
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
                    if let Some(h) = name.strip_suffix(".json")
                        && is_hash(h)
                        && h[2..].starts_with(&prefix)
                    {
                        found.push(h.to_string());
                    }
                }
            }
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

    /// A version and its ancestors, newest first, as far back as this store holds them.
    pub fn history(&self, hash: &str) -> Result<Vec<(String, Version)>> {
        let mut out = Vec::new();
        let mut next = Some(hash.to_string());
        while let Some(h) = next {
            if !self.has(&h) || out.iter().any(|(x, _)| *x == h) {
                break;
            }
            let v = self.get(&h)?;
            next = v.parent.clone();
            out.push((h, v));
        }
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

        let h: Vec<String> = s.history(&b).unwrap().into_iter().map(|(h, _)| h).collect();
        assert_eq!(h, [b.clone(), a.clone()]);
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
