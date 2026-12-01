//! Irie's zen as a Mycylic graph. Irie keeps its calm mode's settings as a chain of versions,
//! format `irie-zen/1`, which it defines in public (Irie's `docs/proposals/zen.md`, §4 and §9).
//! Mycylic reads only what `irie ctl zen export` prints, never Irie's own files, which are sealed.
//!
//! - **An export** is one version a line, oldest first. Each line is the version's exact bytes in
//!   RFC 8785 canonical JSON: `{"created","format":"irie-zen/1","parent"?,"why","zen":{...}}`.
//! - **A version's name** is `sha512:` and the SHA-512 of its line, without the newline. Each line's
//!   `parent` is the name of the line before; the first line has none.
//! - **A version's state** is the digest of its canonical `zen` object alone, so versions with the
//!   same settings share it. Going back to an earlier zen makes a new version on an old state.
//!
//! The graph: each state is a node, sized by how long that zen was kept and listing its versions;
//! each version's step from its parent's state is an edge, labelled by its `why`. A zen is
//! private: its graph stays in this store, and only a hash of it may go on-chain.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::graph::{self, Edge, EdgeKind, Entry, Kind, Node, Version};
use crate::{Context, Result, bail, canon, time};

pub const FORMAT: &str = "irie-zen/1";
/// `source.kind` of a zen's graph.
pub const KIND: &str = "irie-zen";
/// The ref a zen's graph goes to unless `--name` says otherwise.
pub const REF: &str = "irie-zen";
/// More than any zen will hold (a version is about 250 bytes); past it, an export is refused.
pub const MAX_BYTES: usize = 64 << 20;
/// Labels are a state's first `why`, cut to this many characters.
const LABEL_CHARS: usize = 48;

/// One version of a zen, read from an export and checked.
#[derive(Clone, Debug, PartialEq)]
pub struct ZenVersion {
    /// `sha512:` and the SHA-512 of its line.
    pub name: String,
    pub parent: Option<String>,
    /// RFC 3339 in UTC, to the second.
    pub created: String,
    pub why: String,
    /// The settings: an object.
    pub zen: Value,
    /// The digest of the canonical `zen` object.
    pub state: String,
}

impl ZenVersion {
    fn entry(&self) -> Entry {
        Entry {
            name: self.name.clone(),
            created: self.created.clone(),
            why: self.why.clone(),
        }
    }

    fn secs(&self) -> i64 {
        time::parse_rfc3339(&self.created).unwrap_or(0)
    }
}

/// Reads an export, checking every line: its form (RFC 8785, so its SHA-512 is its name), its
/// format, and that its parent is the line before. The first line that fails refuses the whole
/// export, and the error names it.
pub fn read_export(bytes: &[u8]) -> Result<Vec<ZenVersion>> {
    if bytes.len() > MAX_BYTES {
        bail!(
            "the export is {} bytes, more than the {MAX_BYTES} Mycylic reads",
            bytes.len()
        );
    }
    let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    if body.is_empty() {
        bail!("the export is empty: this zen has no versions yet");
    }
    let mut out: Vec<ZenVersion> = Vec::new();
    for (i, line) in body.split(|&b| b == b'\n').enumerate() {
        let v = read_line(line, i + 1, out.last())?;
        out.push(v);
    }
    Ok(out)
}

fn read_line(line: &[u8], n: usize, before: Option<&ZenVersion>) -> Result<ZenVersion> {
    if line.is_empty() {
        bail!("line {n} of the export is empty");
    }
    let value: Value =
        serde_json::from_slice(line).context(|| format!("line {n} of the export is not JSON"))?;
    let canonical = canon::to_vec(&value).context(|| format!("line {n} of the export"))?;
    if canonical != line {
        bail!(
            "line {n} of the export is not in canonical form (RFC 8785), so its SHA-512 is not \
             its name"
        );
    }
    if !integers_only(&value) {
        bail!("line {n} holds a number that isn't whole, and {FORMAT} has no floats");
    }
    let Some(obj) = value.as_object() else {
        bail!("line {n} of the export is not a JSON object");
    };
    let format = obj.get("format").and_then(Value::as_str).unwrap_or("");
    if format != FORMAT {
        bail!("line {n} is format {format:?}, and Mycylic reads {FORMAT}");
    }
    let created = text(obj, "created", n)?;
    if time::normalize(created).as_deref() != Some(created) {
        bail!("line {n} was created {created:?}, not RFC 3339 in UTC to the second");
    }
    let why = text(obj, "why", n)?;
    let Some(zen) = obj.get("zen").filter(|z| z.is_object()) else {
        bail!("line {n} has no zen object");
    };
    let parent = match obj.get("parent") {
        None => None,
        Some(Value::String(p)) if canon::is_digest(p) => Some(p.clone()),
        Some(p) => bail!("line {n} names the parent {p}, which is not a sha512: name"),
    };
    let name = canon::digest(line);
    match (before, &parent) {
        (None, None) => {}
        (None, Some(p)) => bail!(
            "line 1 names the parent {p}, but an export starts at a zen's first version, which has none"
        ),
        (Some(b), None) => bail!("line {n} names no parent, but follows {}", b.name),
        (Some(b), Some(p)) if *p != b.name => bail!(
            "line {n} names the parent {p}, but line {} hashes to {}",
            n - 1,
            b.name
        ),
        (Some(_), Some(_)) => {}
    }
    Ok(ZenVersion {
        name,
        parent,
        created: created.to_string(),
        why: why.to_string(),
        state: canon::digest(&canon::to_vec(zen)?),
        zen: zen.clone(),
    })
}

/// Every number a whole one, as `irie-zen/1` says (Irie's `docs/proposals/zen.md` §4). Canonical
/// JSON itself takes any number within ±2^53, so this keeps zen to its own rule.
fn integers_only(v: &Value) -> bool {
    match v {
        Value::Number(n) => !n.is_f64(),
        Value::Array(items) => items.iter().all(integers_only),
        Value::Object(map) => map.values().all(integers_only),
        _ => true,
    }
}

fn text<'a>(obj: &'a Map<String, Value>, key: &str, n: usize) -> Result<&'a str> {
    obj.get(key)
        .and_then(Value::as_str)
        .context(|| format!("line {n} has no {key}"))
}

/// Checks an export against what `irie ctl zen log -n 1 --json` printed just before it: the
/// newest version must be in the export (so it was not cut short), and Irie's state for it must
/// be the one Mycylic works out (so both read the settings the same way).
pub fn check_head(history: &[ZenVersion], log_json: &[u8]) -> Result<()> {
    let list: Vec<Value> = serde_json::from_slice(log_json)
        .context(|| "reading what `irie ctl zen log -n 1 --json` printed")?;
    let Some(head) = list.first() else {
        bail!(
            "Irie lists no zen versions, but its export holds {}",
            history.len()
        );
    };
    let name = head["name"]
        .as_str()
        .context(|| "`irie ctl zen log --json` gave a version with no name")?;
    let Some(v) = history.iter().find(|v| v.name == name) else {
        bail!(
            "Irie's newest zen version is {name}, but its export doesn't hold it: nothing was \
             imported; try again"
        );
    };
    if let Some(state) = head["state"].as_str()
        && state != v.state
    {
        bail!(
            "Irie gives {name} the state {state}, and Mycylic works out {}: they should agree, so \
             nothing was imported",
            v.state
        );
    }
    Ok(())
}

/// How a new export stands to the zen graph a ref already holds.
#[derive(Debug, PartialEq, Eq)]
pub enum Since {
    /// Its newest version is the one the ref has.
    Same,
    /// It carries on from the ref's newest version.
    Newer,
    /// It ends at a version the ref already has, with later ones after it.
    Older,
    /// It doesn't hold the ref's newest version: the zen started over.
    Apart,
}

/// Compares an export with the zen graph a ref holds.
pub fn since(old: &Version, history: &[ZenVersion]) -> Result<Since> {
    if old.source["kind"] != KIND {
        bail!("that ref holds a graph of something other than Irie's zen");
    }
    let Some(new_head) = history.last() else {
        bail!("the export is empty");
    };
    let old_head = old.source["head"].as_str().unwrap_or("");
    if new_head.name == old_head {
        return Ok(Since::Same);
    }
    if history.iter().any(|v| v.name == old_head) {
        return Ok(Since::Newer);
    }
    let had: BTreeSet<&str> = old
        .nodes
        .iter()
        .flat_map(|n| n.versions.iter().map(|e| e.name.as_str()))
        .collect();
    Ok(if had.contains(new_head.name.as_str()) {
        Since::Older
    } else {
        Since::Apart
    })
}

/// The graph of a zen's history, following `parent` (the ref's last version, if any). It holds
/// nothing that changes between runs, so the same history always makes the same graph.
pub fn graph(history: &[ZenVersion], parent: Option<String>) -> Result<Version> {
    let Some(head) = history.last() else {
        bail!("a zen with no versions has no graph");
    };
    struct State {
        settings: Value,
        versions: Vec<Entry>,
        kept: u64,
    }
    let mut order: Vec<&str> = Vec::new();
    let mut states: BTreeMap<&str, State> = BTreeMap::new();
    for (i, v) in history.iter().enumerate() {
        let st = states.entry(&v.state).or_insert_with(|| {
            order.push(&v.state);
            State {
                settings: v.zen.clone(),
                versions: Vec::new(),
                kept: 0,
            }
        });
        st.versions.push(v.entry());
        // Kept until the next version replaced it; the newest is still running.
        if let Some(next) = history.get(i + 1) {
            st.kept += u64::try_from(next.secs() - v.secs()).unwrap_or(0);
        }
    }
    let nodes = order
        .iter()
        .map(|id| {
            let st = &states[id];
            Node {
                id: id.to_string(),
                kind: Kind::State,
                label: label(id, &st.versions),
                balance: None,
                share: None,
                tags: Vec::new(),
                versions: st.versions.clone(),
                kept: Some(st.kept),
                settings: Some(st.settings.clone()),
                metadata: None,
            }
        })
        .collect();

    let mut steps: BTreeMap<(&str, &str), Vec<Entry>> = BTreeMap::new();
    for w in history.windows(2) {
        steps
            .entry((&w[0].state, &w[1].state))
            .or_default()
            .push(w[1].entry());
    }
    let edges = steps
        .into_iter()
        .map(|((from, to), list)| Edge {
            from: from.to_string(),
            to: to.to_string(),
            kind: EdgeKind::Step,
            count: Some(list.len() as u64),
            total: None,
            first: Some(list[0].created.clone()),
            last: Some(list[list.len() - 1].created.clone()),
            steps: list,
            relation: None,
            label: None,
            metadata: None,
        })
        .collect();

    let v = Version {
        format: graph::FORMAT.into(),
        parent,
        // The newest version's time, not the clock's: importing the same zen twice gives the same
        // graph, and nothing says when the import ran.
        created: head.created.clone(),
        source: json!({
            "kind": KIND,
            "format": FORMAT,
            "private": true,
            "versions": history.len(),
            "states": order.len(),
            "first": history[0].created,
            "head": head.name,
            "now": head.state,
            "since": head.created,
        }),
        nodes,
        edges,
    };
    v.check()?;
    Ok(v)
}

/// A state's label: the `why` of the first version that had it, which says what that zen was.
fn label(id: &str, versions: &[Entry]) -> String {
    let why = versions
        .iter()
        .map(|e| e.why.trim())
        .find(|w| !w.is_empty());
    match why {
        Some(w) if w.chars().count() > LABEL_CHARS => {
            let cut: String = w.chars().take(LABEL_CHARS - 1).collect();
            format!("{}…", cut.trim_end())
        }
        Some(w) => w.to_string(),
        None => format!("zen {}", &id[7..13]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPORT: &[u8] = include_bytes!("../tests/it/fixtures/irie-zen-export.jsonl");
    const HEAD: &[u8] = include_bytes!("../tests/it/fixtures/irie-zen-head.json");
    // From `shasum -a 512` (tests/it/fixtures/make-irie-zen.sh), not from Mycylic.
    const V1: &str = "sha512:ba48641178c8cae352764b3fad9d18cf655ff66887431f6c6ea3a00eb917e4318759c35683cde058cc0a65e4db56a253db2dfe3e428cff8212a8273ab51327dd";
    const V7: &str = "sha512:521c2c82014e805f6c00054ca17b7b5a36ce347afbe335f59a1e3f7249bc62ff95a49b3ae8110bbaea76d720ce01925c8459ef043889fb31939f597149e8f8d9";
    const S1: &str = "sha512:6558a784d36ec63c2eda57462d33d27d41cc4c204acf97c08cf76f20ce9497f1458347891920d889cf4479029fac12c0ef1faf34b4efa7ee68a70d0384a0ef01";
    const S2: &str = "sha512:23ba8175fe54a6c448f72d0797fa6932f1d655ffba1460fd90a4f9193469756de54fd3fd9e3f1da426755978d11b211ff5e1c7e2dc6d7ce244cd465b173934c2";
    const S3: &str = "sha512:b1e6c490f5dc4fcd630ea1f555dc64b5b00c9d1ca81aa21d3c4b4144e1cb02d951117449f1ba568164ede8251ef8af811746f0f120e4fbe119a461fdc518b0c0";
    const S4: &str = "sha512:8932b4e11a3a182ca33c2b3d81983621b63a875c3e4c6937bb63be71ede70ad142f57bc29ded89229d0fd11e2729952cf2e8fd9846bbcae40c404fb6e107ed73";

    fn lines() -> Vec<Vec<u8>> {
        EXPORT
            .strip_suffix(b"\n")
            .unwrap()
            .split(|&b| b == b'\n')
            .map(<[u8]>::to_vec)
            .collect()
    }

    fn join(lines: &[Vec<u8>]) -> Vec<u8> {
        let mut out = lines.join(&b'\n');
        out.push(b'\n');
        out
    }

    fn err(bytes: &[u8]) -> String {
        read_export(bytes).unwrap_err().to_string()
    }

    #[test]
    fn reads_a_checked_export() {
        let h = read_export(EXPORT).unwrap();
        assert_eq!(h.len(), 7);
        assert_eq!((h[0].name.as_str(), h[0].parent.as_deref()), (V1, None));
        assert_eq!(h[6].name, V7);
        for w in h.windows(2) {
            assert_eq!(w[1].parent.as_deref(), Some(w[0].name.as_str()));
        }
        let states: Vec<&str> = h.iter().map(|v| v.state.as_str()).collect();
        assert_eq!(states, [S1, S2, S3, S2, S4, S3, S2]);
        assert_eq!(h[4].why, "The \"edge\" layout — more room");
        assert_eq!(h[3].why, "Back to fcfd5a…");
        assert_eq!(h[2].zen["breaks"], 50);
        // Without the last newline, too.
        assert_eq!(read_export(&EXPORT[..EXPORT.len() - 1]).unwrap(), h);
        check_head(&h, HEAD).unwrap();
    }

    #[test]
    fn refuses_a_broken_chain_and_names_the_line() {
        let mut l = lines();
        // A changed setting on line 3: canonical still, but line 4's parent no longer matches.
        l[2] = String::from_utf8(l[2].clone())
            .unwrap()
            .replace("\"breaks\":50", "\"breaks\":55")
            .into_bytes();
        let e = err(&join(&l));
        assert!(
            e.starts_with("line 4 names the parent sha512:5d6a08"),
            "{e}"
        );
        assert!(e.contains("but line 3 hashes to sha512:"), "{e}");

        let mut l = lines();
        l.swap(3, 4);
        assert!(err(&join(&l)).starts_with("line 4 names the parent"));

        let l = lines();
        assert!(err(&join(&l[1..])).starts_with("line 1 names the parent"));

        let mut l = lines();
        l.remove(2);
        assert!(err(&join(&l)).starts_with("line 3 names the parent"));
    }

    #[test]
    fn refuses_lines_that_are_not_canonical_or_not_zen() {
        let mut l = lines();
        l[1] = String::from_utf8(l[1].clone())
            .unwrap()
            .replacen(":", ": ", 1)
            .into_bytes();
        assert!(err(&join(&l)).contains("line 2 of the export is not in canonical form"));

        let mut l = lines();
        l[0].push(b'\r');
        assert!(err(&join(&l)).contains("line 1 of the export is not in canonical form"));

        let fmt = |line: &str| err(format!("{line}\n").as_bytes());
        assert!(fmt("not json").starts_with("line 1 of the export is not JSON"));
        assert!(fmt("[1,2]").contains("not a JSON object"));
        assert!(
            fmt(r#"{"created":"2026-11-15T09:00:00Z","format":"irie-zen/2","why":"","zen":{}}"#)
                .contains("format \"irie-zen/2\"")
        );
        assert!(
            fmt(r#"{"created":"2026-11-15T09:00:00.5Z","format":"irie-zen/1","why":"","zen":{}}"#)
                .contains("not RFC 3339 in UTC to the second")
        );
        assert!(fmt(r#"{"created":"2026-11-15T09:00:00Z","format":"irie-zen/1","why":"","zen":{"dim":0.5}}"#)
            .contains("no floats"));
        assert!(fmt(r#"{"created":"2026-11-15T09:00:00Z","format":"irie-zen/1","why":"","zen":{"a":[{"b":1e-7}]}}"#)
            .contains("no floats"));
        assert!(fmt(r#"{"created":"2026-11-15T09:00:00Z","format":"irie-zen/1","why":"","zen":{"dim":5.0}}"#)
            .contains("not in canonical form"));
        assert!(
            fmt(r#"{"created":"2026-11-15T09:00:00Z","format":"irie-zen/1","why":""}"#)
                .contains("no zen object")
        );
        assert!(fmt(r#"{"created":"2026-11-15T09:00:00Z","format":"irie-zen/1","parent":"0x12","why":"","zen":{}}"#)
            .contains("not a sha512: name"));
        assert!(err(b"").contains("empty"));
        assert!(err(b"\n").contains("empty"));
        let mut l = lines();
        l.insert(2, Vec::new());
        assert!(err(&join(&l)).contains("line 3 of the export is empty"));
    }

    #[test]
    fn the_head_must_be_in_the_export_with_the_same_state() {
        let h = read_export(EXPORT).unwrap();
        check_head(&h[..6], HEAD).unwrap_err();
        let wrong = String::from_utf8(HEAD.to_vec()).unwrap().replace(S2, S3);
        assert!(
            check_head(&h, wrong.as_bytes())
                .unwrap_err()
                .to_string()
                .contains("should agree")
        );
        assert!(check_head(&h, b"[]").is_err());
        assert!(check_head(&h, b"nope").is_err());
    }

    #[test]
    fn graphs_states_and_steps() {
        let h = read_export(EXPORT).unwrap();
        let v = graph(&h, None).unwrap();
        assert_eq!(v.created, "2026-11-20T10:00:00Z");
        assert_eq!(v.source["head"], V7);
        assert_eq!(v.source["now"], S2);
        assert_eq!(v.source["private"], true);
        assert_eq!(
            (v.source["versions"].as_u64(), v.source["states"].as_u64()),
            (Some(7), Some(4))
        );

        let node = |id: &str| v.nodes.iter().find(|n| n.id == id).unwrap();
        // 09:00 to 09:20; then twice, 22h40m and 10h15m; 37h30m and 22h; 28h15m.
        assert_eq!(node(S1).kept, Some(1_200));
        assert_eq!(node(S2).kept, Some(81_600 + 36_900));
        assert_eq!(node(S3).kept, Some(135_000 + 79_200));
        assert_eq!(node(S4).kept, Some(101_700));
        assert_eq!(node(S1).label, "Your zen as it was");
        assert_eq!(node(S4).label, "The \"edge\" layout — more room");
        assert_eq!(node(S2).versions.len(), 3);
        assert_eq!(node(S2).settings.as_ref().unwrap()["text_size"], 16);

        let ties: Vec<(&str, &str, u64)> = v
            .edges
            .iter()
            .map(|e| (e.from.as_str(), e.to.as_str(), e.count.unwrap_or(0)))
            .collect();
        assert_eq!(ties.len(), 5);
        for t in [
            (S1, S2, 1),
            (S2, S3, 1),
            (S3, S2, 2),
            (S2, S4, 1),
            (S4, S3, 1),
        ] {
            assert!(ties.contains(&t), "{t:?}");
        }
        let back = v.edges.iter().find(|e| e.from == S3 && e.to == S2).unwrap();
        assert_eq!(back.steps[0].why, "Back to fcfd5a…");
        assert_eq!(
            (back.first.as_deref(), back.last.as_deref()),
            (Some("2026-11-17T21:30:00Z"), Some("2026-11-20T10:00:00Z"))
        );

        // The same history makes the same graph, and it reads back from its own bytes.
        assert_eq!(graph(&h, None).unwrap().hash().unwrap(), v.hash().unwrap());
        assert_eq!(Version::from_canonical(&v.canonical().unwrap()).unwrap(), {
            let mut c = v.clone();
            c.nodes.sort_by(|a, b| a.id.cmp(&b.id));
            c.edges
                .sort_by(|a, b| (&a.from, &a.to).cmp(&(&b.from, &b.to)));
            c
        });
    }

    #[test]
    fn a_state_must_match_its_settings() {
        let h = read_export(EXPORT).unwrap();
        let mut v = graph(&h, None).unwrap();
        v.nodes[0].settings.as_mut().unwrap()["text_size"] = json!(12);
        assert!(
            v.check()
                .unwrap_err()
                .to_string()
                .contains("not the digest of its settings")
        );
    }

    #[test]
    fn compares_with_what_a_ref_holds() {
        let h = read_export(EXPORT).unwrap();
        let old = graph(&h[..4], None).unwrap();
        assert_eq!(since(&old, &h).unwrap(), Since::Newer);
        assert_eq!(since(&old, &h[..4]).unwrap(), Since::Same);
        assert_eq!(since(&old, &h[..2]).unwrap(), Since::Older);
        // A ref whose zen holds none of these versions: the zen started over.
        let mut apart = graph(&h, None).unwrap();
        apart.source["head"] = json!(format!("sha512:{}", "0".repeat(128)));
        apart.nodes.iter_mut().for_each(|n| n.versions.clear());
        assert_eq!(since(&apart, &h).unwrap(), Since::Apart);
        let mut token = apart.clone();
        token.source["kind"] = json!("token");
        assert!(since(&token, &h).is_err());
    }

    #[test]
    fn labels_are_cut_on_characters() {
        let e = |why: &str| Entry {
            name: V1.into(),
            created: "2026-11-15T09:00:00Z".into(),
            why: why.into(),
        };
        let long = "é".repeat(60);
        let l = label(S1, &[e(&long)]);
        assert_eq!(l.chars().count(), LABEL_CHARS);
        assert!(l.ends_with('…'));
        assert_eq!(label(S1, &[e("  "), e("Later")]), "Later");
        assert_eq!(label(S1, &[e("")]), "zen 6558a7");
    }
}
