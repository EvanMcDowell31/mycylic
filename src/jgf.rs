//! A JSON Graph Format file, version 2 (JGF, <https://jsongraphformat.info>), as a Mycylic graph.
//!
//! - **The file** is `{"graph": {...}}`. Its graph may have an `id`, `label`, `type`, `directed`
//!   and `metadata`, which the version keeps whole in `source.graph`, then `nodes` (an object keyed
//!   by id) and `edges` (a list).
//! - **A node** may have a `label` and `metadata`. It becomes an `item` keeping both. A node with
//!   no label shows its id instead.
//! - **An edge** joins `source` to `target` and may have a `relation`, `label` and `metadata`. It
//!   becomes a `link` keeping all three.
//! - **Refused, so nothing is lost on the way in:**
//!   - a file of several graphs (`graphs`), and hyperedges
//!   - an edge's own `id` or `directed`, which Mycylic doesn't keep yet
//!   - a key the format doesn't define, and a key twice in one object
//!   - an edge to a node that isn't there
//!   - a number past ±2^53 (see [`crate::canon`])
//!
//!   The first problem refuses the whole file, and the error says where it is.
//!
//! A file's graph is private. Mycylic can't vouch that all of it is already public, so it stays in
//! this store, and only its hash may go on-chain.

use std::collections::BTreeSet;
use std::fmt;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value, json};

use crate::graph::{self, Edge, EdgeKind, Kind, Node, Version};
use crate::{Context, Result, bail, canon};

/// `source.kind` of a graph read from a JSON Graph file.
pub const KIND: &str = "jgf";
/// What is read: JSON Graph Format, version 2.
pub const FORMAT: &str = "jgf/2";
/// Past this many bytes, a file is refused.
pub const MAX_BYTES: usize = 64 << 20;
/// A title's length, in characters, at most.
const TITLE_CHARS: usize = 200;

/// A JSON Graph file, read and checked.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    /// `sha512:` and the SHA-512 of the bytes read, so a graph can be matched to its file.
    pub digest: String,
    /// The graph's own fields other than its nodes and edges: `id`, `label`, `type`, `directed`
    /// and `metadata`, whichever it has.
    pub graph: Map<String, Value>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

impl File {
    /// The title a graph takes when none is given: its label, else its id.
    pub fn title(&self) -> String {
        ["label", "id"]
            .iter()
            .filter_map(|k| self.graph.get(*k).and_then(Value::as_str))
            .map(one_line)
            .find(|t| !t.is_empty())
            .unwrap_or_else(|| "A JSON Graph".into())
    }
}

/// Reads a JSON Graph file, checking all of it. The first problem refuses the whole file.
pub fn read(bytes: &[u8]) -> Result<File> {
    if bytes.len() > MAX_BYTES {
        bail!(
            "the file is {} bytes, more than the {MAX_BYTES} Mycylic reads",
            bytes.len()
        );
    }
    let Strict(doc) =
        serde_json::from_slice(bytes).context(|| "the file isn't JSON Mycylic can read")?;
    let Value::Object(mut top) = doc else {
        bail!("a JSON Graph file is an object, {{\"graph\": {{...}}}}");
    };
    if top.contains_key("graphs") {
        bail!("this file holds a list of graphs (\"graphs\"), and Mycylic imports one at a time");
    }
    let Some(g) = top.remove("graph") else {
        bail!("this file has no \"graph\": a JSON Graph file is {{\"graph\": {{...}}}}");
    };
    if let Some(k) = top.keys().next() {
        bail!("the file has {k:?} beside its graph, which JSON Graph doesn't define");
    }
    let Value::Object(mut g) = g else {
        bail!("the file's \"graph\" is {}, not an object", what(&g));
    };
    if g.contains_key("hyperedges") {
        bail!("this graph has hyperedges, and a Mycylic edge joins two nodes");
    }
    let nodes = match g.remove("nodes") {
        None => Map::new(),
        Some(Value::Object(m)) => m,
        Some(Value::Array(_)) => bail!(
            "this graph's nodes are a list, as in JSON Graph version 1; Mycylic reads version 2, \
             whose nodes are an object keyed by id"
        ),
        Some(v) => bail!("the graph's \"nodes\" is {}, not an object", what(&v)),
    };
    let edges = match g.remove("edges") {
        None => Vec::new(),
        Some(Value::Array(a)) => a,
        Some(v) => bail!("the graph's \"edges\" is {}, not a list", what(&v)),
    };
    for (k, v) in &g {
        let (ok, want) = match k.as_str() {
            "id" | "label" | "type" => (v.is_string(), "text"),
            "directed" => (v.is_boolean(), "true or false"),
            "metadata" => (v.is_object(), "an object"),
            _ => bail!("the graph has {k:?}, which JSON Graph doesn't define"),
        };
        if !ok {
            bail!("the graph's {k:?} is {}, not {want}", what(v));
        }
    }
    canon::to_vec(&g).context(|| "the graph's own fields")?;

    let mut items = Vec::with_capacity(nodes.len());
    for (id, n) in nodes {
        let at = || format!("node {id:?}");
        if id.is_empty() {
            bail!("a node has an empty id");
        }
        let Value::Object(mut n) = n else {
            bail!("{} is {}, not an object", at(), what(&n));
        };
        let label = take_text(&mut n, "label", &at)?;
        let metadata = take_object(&mut n, "metadata", &at)?;
        if let Some(k) = n.keys().next() {
            bail!(
                "{} has {k:?}, which JSON Graph doesn't define for a node",
                at()
            );
        }
        if let Some(m) = &metadata {
            canon::to_vec(m).context(|| format!("{}'s metadata", at()))?;
        }
        items.push(Node {
            label: label.unwrap_or_else(|| id.clone()),
            id,
            kind: Kind::Item,
            balance: None,
            share: None,
            tags: Vec::new(),
            versions: Vec::new(),
            kept: None,
            settings: None,
            metadata,
        });
    }

    let ids: BTreeSet<&str> = items.iter().map(|n| n.id.as_str()).collect();
    let count = edges.len();
    let mut links = Vec::with_capacity(count);
    for (i, e) in edges.into_iter().enumerate() {
        let at = || format!("edge {} of {count}", i + 1);
        let Value::Object(mut e) = e else {
            bail!("{} is {}, not an object", at(), what(&e));
        };
        let source =
            take_text(&mut e, "source", &at)?.context(|| format!("{} has no source", at()))?;
        let target =
            take_text(&mut e, "target", &at)?.context(|| format!("{} has no target", at()))?;
        let at = || format!("edge {} of {count} ({source} → {target})", i + 1);
        let relation = take_text(&mut e, "relation", &at)?;
        let label = take_text(&mut e, "label", &at)?;
        let metadata = take_object(&mut e, "metadata", &at)?;
        for (key, has) in [("id", "its own id"), ("directed", "its own direction")] {
            if e.contains_key(key) {
                bail!(
                    "{} has {has} ({key:?}), which Mycylic doesn't keep yet",
                    at()
                );
            }
        }
        if let Some(k) = e.keys().next() {
            bail!(
                "{} has {k:?}, which JSON Graph doesn't define for an edge",
                at()
            );
        }
        for end in [&source, &target] {
            if !ids.contains(end.as_str()) {
                bail!("{} names the node {end:?}, which isn't in the file", at());
            }
        }
        if let Some(m) = &metadata {
            canon::to_vec(m).context(|| format!("{}'s metadata", at()))?;
        }
        links.push(Edge {
            from: source,
            to: target,
            kind: EdgeKind::Link,
            count: None,
            total: None,
            first: None,
            last: None,
            steps: Vec::new(),
            relation,
            label,
            metadata,
        });
    }
    Ok(File {
        digest: canon::digest(bytes),
        graph: g,
        nodes: items,
        edges: links,
    })
}

/// The graph of a file under `title`, following `parent` (the ref's last version, if any).
pub fn graph(file: &File, title: &str, parent: Option<String>, created: String) -> Result<Version> {
    let v = Version {
        format: graph::FORMAT.into(),
        parent,
        created,
        source: json!({
            "kind": KIND,
            "format": FORMAT,
            "private": true,
            "title": title,
            "file": file.digest,
            "graph": file.graph,
        }),
        nodes: file.nodes.clone(),
        edges: file.edges.clone(),
    };
    v.check()?;
    Ok(v)
}

/// Whether `new` holds just what `old` does, apart from when it was made and what it follows.
pub fn same(old: &Version, new: &Version) -> Result<bool> {
    let mut probe = new.clone();
    probe.created.clone_from(&old.created);
    probe.parent.clone_from(&old.parent);
    Ok(probe.canonical()? == old.canonical()?)
}

/// A title given with `--title`: one line, trimmed, not empty, at most 200 characters.
pub fn check_title(given: &str) -> Result<String> {
    let t = given.trim();
    if t.is_empty() {
        bail!("--title needs some text");
    }
    if t.chars().any(char::is_control) {
        bail!("--title takes one line of text");
    }
    if t.chars().count() > TITLE_CHARS {
        bail!("--title takes at most {TITLE_CHARS} characters");
    }
    Ok(t.to_string())
}

/// Text as a title: one line, trimmed, at most 200 characters.
fn one_line(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    flat.trim()
        .chars()
        .take(TITLE_CHARS)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// The ref a file's graph goes to unless `--name` says otherwise: its title in lower case, with a
/// dash for each run of anything but letters and digits, such as `local-models-vs-claude-1-dec-2026`.
pub fn ref_for(title: &str) -> String {
    let mut s = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            s.push(c);
        } else if !s.is_empty() && !s.ends_with('-') {
            s.push('-');
        }
    }
    if s.starts_with("0x") {
        s.insert_str(0, "graph-"); // 0x starts a hash, never a ref
    }
    s.truncate(64);
    match s.trim_end_matches('-') {
        "" => "graph".into(),
        s => s.into(),
    }
}

/// Takes a text field out of an object, if it's there.
fn take_text(
    o: &mut Map<String, Value>,
    key: &str,
    at: &dyn Fn() -> String,
) -> Result<Option<String>> {
    match o.remove(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(v) => bail!("{}'s {key:?} is {}, not text", at(), what(&v)),
    }
}

/// Takes an object field out of an object, if it's there.
fn take_object(
    o: &mut Map<String, Value>,
    key: &str,
    at: &dyn Fn() -> String,
) -> Result<Option<Value>> {
    match o.remove(key) {
        None => Ok(None),
        Some(v @ Value::Object(_)) => Ok(Some(v)),
        Some(v) => bail!("{}'s {key:?} is {}, not an object", at(), what(&v)),
    }
}

fn what(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "true or false",
        Value::Number(_) => "a number",
        Value::String(_) => "text",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// JSON read strictly: a key twice in one object is refused, where serde_json would keep the last
/// one and drop the other without a word.
struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Strict, D::Error> {
        d.deserialize_any(StrictVisitor).map(Strict)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON")
    }

    fn visit_bool<E>(self, b: bool) -> std::result::Result<Value, E> {
        Ok(Value::Bool(b))
    }

    fn visit_i64<E>(self, i: i64) -> std::result::Result<Value, E> {
        Ok(Value::from(i))
    }

    fn visit_u64<E>(self, u: u64) -> std::result::Result<Value, E> {
        Ok(Value::from(u))
    }

    fn visit_f64<E: de::Error>(self, f: f64) -> std::result::Result<Value, E> {
        serde_json::Number::from_f64(f)
            .map(Value::Number)
            .ok_or_else(|| E::custom(format!("JSON has no {f}")))
    }

    fn visit_str<E>(self, s: &str) -> std::result::Result<Value, E> {
        Ok(Value::String(s.to_owned()))
    }

    fn visit_string<E>(self, s: String) -> std::result::Result<Value, E> {
        Ok(Value::String(s))
    }

    fn visit_unit<E>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(v)) = seq.next_element()? {
            items.push(v);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Value, A::Error> {
        let mut m = Map::new();
        while let Some(k) = map.next_key::<String>()? {
            if m.contains_key(&k) {
                return Err(de::Error::custom(format!(
                    "the key {k:?} appears twice in one object"
                )));
            }
            let Strict(v) = map.next_value()?;
            m.insert(k, v);
        }
        Ok(Value::Object(m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made up: a small orchard, nothing anyone owns.
    const FILE: &str = r#"{
  "graph": {
    "id": "orchard",
    "label": "An orchard, made up",
    "type": "test",
    "directed": true,
    "metadata": {"made": "2026-12-01", "rows": [1, 2.5, "three"]},
    "nodes": {
      "apple": {"label": "Apple", "metadata": {"kind": "tree", "height_m": 4.25, "yield": 0.05, "wild": false, "note": null}},
      "pear": {"label": "Pear \"Conference\"", "metadata": {"kind": "tree", "height_m": 3}},
      "north": {"label": "North field", "metadata": {"kind": "field", "where": {"lat": -1.5, "rows": [1, 2]}}},
      "quince": {"metadata": {"kind": "tree"}},
      "grafting": {"label": "Grafting"}
    },
    "edges": [
      {"source": "apple", "target": "north", "relation": "grows-in", "metadata": {"since": 2019}},
      {"source": "pear", "target": "north", "relation": "grows-in", "metadata": {"since": 2021, "share": 12.5}},
      {"source": "pear", "target": "apple", "relation": "grafted-onto", "label": "on its roots", "metadata": {}},
      {"source": "pear", "target": "apple", "relation": "grafted-onto", "metadata": {"year": 2020}},
      {"source": "quince", "target": "grafting", "relation": "uses"},
      {"source": "apple", "target": "apple"}
    ]
  }
}"#;

    fn err(text: &str) -> String {
        read(text.as_bytes()).unwrap_err().to_string()
    }

    #[test]
    fn keeps_every_label_relation_and_metadata() {
        let f = read(FILE.as_bytes()).unwrap();
        assert_eq!(f.digest, canon::digest(FILE.as_bytes()));
        assert_eq!(f.title(), "An orchard, made up");
        assert_eq!(f.graph["metadata"]["rows"], json!([1, 2.5, "three"]));
        assert_eq!(f.graph["directed"], true);
        assert_eq!((f.nodes.len(), f.edges.len()), (5, 6));
        let node = |id: &str| f.nodes.iter().find(|n| n.id == id).unwrap();
        assert_eq!(node("pear").label, "Pear \"Conference\"");
        assert_eq!(node("quince").label, "quince", "no label: its id");
        assert_eq!(node("grafting").metadata, None);
        let apple = node("apple").metadata.clone().unwrap();
        assert_eq!(
            apple,
            json!({"kind": "tree", "height_m": 4.25, "yield": 0.05, "wild": false, "note": null})
        );
        assert!(f.nodes.iter().all(|n| n.kind == Kind::Item));
        let e = &f.edges[2];
        assert_eq!(
            (
                e.relation.as_deref(),
                e.label.as_deref(),
                e.metadata.clone()
            ),
            (Some("grafted-onto"), Some("on its roots"), Some(json!({})))
        );
        assert_eq!(f.edges[5].relation, None);
        assert_eq!(f.edges[5].metadata, None);
        assert!(
            f.edges
                .iter()
                .all(|e| e.kind == EdgeKind::Link && e.count.is_none())
        );
    }

    #[test]
    fn its_graph_reads_back_from_its_own_bytes() {
        let f = read(FILE.as_bytes()).unwrap();
        let v = graph(&f, "Orchard", None, "2026-12-01T12:00:00Z".into()).unwrap();
        assert_eq!(v.source["kind"], KIND);
        assert_eq!(v.source["private"], true);
        assert_eq!(v.source["title"], "Orchard");
        assert_eq!(v.source["file"], f.digest);
        assert_eq!(v.source["graph"]["id"], "orchard");
        let bytes = v.canonical().unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains(r#""height_m":4.25"#), "{text}");
        assert!(text.contains(r#""rows":[1,2.5,"three"]"#), "{text}");
        let back = Version::from_canonical(&bytes).unwrap();
        assert_eq!(back.canonical().unwrap(), bytes);
        assert_eq!(back.nodes.len(), 5);
        assert_eq!(back.edges.len(), 6);
        // The two grafts share their ends and relation; their labels and metadata order them.
        let grafts: Vec<_> = back
            .edges
            .iter()
            .filter(|e| e.relation.as_deref() == Some("grafted-onto"))
            .map(|e| e.label.clone())
            .collect();
        assert_eq!(grafts, [None, Some("on its roots".to_string())]);
        // Pinned, so a change to the format can't slip by unnoticed. A separate Python rebuild of
        // these bytes (RFC 8785 by hand, then hashlib's SHA-512) gave the same hash.
        assert_eq!(
            v.hash().unwrap(),
            "0x33b704503e6490a94a2ea92254d010992fc4286b43e58104d633fc32eac07c58c085e40656162b70606f761f8867cee98a729169fb076fee3a8e50be9cca3446"
        );
    }

    #[test]
    fn the_same_file_makes_the_same_graph_in_any_order() {
        let a = read(FILE.as_bytes()).unwrap();
        let mut b = a.clone();
        b.nodes.reverse();
        b.edges.reverse();
        let created = "2026-12-01T12:00:00Z".to_string();
        let va = graph(&a, "Orchard", None, created.clone()).unwrap();
        let vb = graph(&b, "Orchard", None, created).unwrap();
        assert_eq!(va.hash().unwrap(), vb.hash().unwrap());
        let later = graph(
            &a,
            "Orchard",
            Some(va.hash().unwrap()),
            "2026-12-02T00:00:00Z".into(),
        )
        .unwrap();
        assert!(same(&va, &later).unwrap());
        let renamed = graph(&a, "Orchard, renamed", None, "2026-12-01T12:00:00Z".into()).unwrap();
        assert!(!same(&va, &renamed).unwrap());
    }

    #[test]
    fn refuses_what_it_would_lose() {
        let cases = [
            (r#"{"graphs": []}"#, "list of graphs"),
            (
                r#"{"graph": {"nodes": {}}, "other": 1}"#,
                "\"other\" beside its graph",
            ),
            (r#"[]"#, "is an object"),
            (r#"{}"#, "has no \"graph\""),
            (r#"{"graph": {"hyperedges": []}}"#, "hyperedges"),
            (r#"{"graph": {"nodes": [{"id": "a"}]}}"#, "version 1"),
            (
                r#"{"graph": {"style": "x"}}"#,
                "\"style\", which JSON Graph doesn't define",
            ),
            (r#"{"graph": {"directed": "yes"}}"#, "not true or false"),
            (
                r#"{"graph": {"nodes": {"a": {"label": "A", "colour": "red"}}}}"#,
                "node \"a\" has \"colour\"",
            ),
            (
                r#"{"graph": {"nodes": {"a": {"label": 3}}}}"#,
                "\"label\" is a number, not text",
            ),
            (
                r#"{"graph": {"nodes": {"a": {"metadata": [1]}}}}"#,
                "\"metadata\" is a list, not an object",
            ),
            (r#"{"graph": {"nodes": {"": {}}}}"#, "empty id"),
            (
                r#"{"graph": {"nodes": {"a": {}, "a": {}}}}"#,
                "\"a\" appears twice",
            ),
            (
                r#"{"graph": {"nodes": {"a": {"metadata": {"k": 1, "k": 2}}}}}"#,
                "\"k\" appears twice",
            ),
            (
                r#"{"graph": {"nodes": {"a": {}}, "edges": [{"source": "a", "target": "b"}]}}"#,
                "names the node \"b\", which isn't in the file",
            ),
            (
                r#"{"graph": {"nodes": {"a": {}}, "edges": [{"target": "a"}]}}"#,
                "edge 1 of 1 has no source",
            ),
            (
                r#"{"graph": {"nodes": {"a": {}}, "edges": [{"source": "a", "target": "a", "id": "e1"}]}}"#,
                "its own id",
            ),
            (
                r#"{"graph": {"nodes": {"a": {}}, "edges": [{"source": "a", "target": "a", "directed": false}]}}"#,
                "its own direction",
            ),
            (
                r#"{"graph": {"nodes": {"a": {}}, "edges": [{"source": "a", "target": "a", "weight": 2}]}}"#,
                "has \"weight\"",
            ),
            (
                r#"{"graph": {"nodes": {"a": {"metadata": {"n": 1e16}}}}}"#,
                "within ±2^53",
            ),
            (
                r#"{"graph": {"nodes": {"a": {"metadata": {"n": 18446744073709551615}}}}}"#,
                "within ±2^53",
            ),
            ("{\"graph\": {}", "isn't JSON"),
        ];
        for (text, says) in cases {
            let e = err(text);
            assert!(e.contains(says), "{text}: {e}");
        }
    }

    #[test]
    fn titles_and_ref_names() {
        assert_eq!(
            ref_for("Local models vs Claude (1 Dec 2026)"),
            "local-models-vs-claude-1-dec-2026"
        );
        assert_eq!(ref_for("  --Orchard!!  "), "orchard");
        assert_eq!(ref_for(""), "graph");
        assert_eq!(ref_for("€€€"), "graph");
        assert_eq!(ref_for("0xBTC holders"), "graph-0xbtc-holders");
        let long = ref_for(&"word ".repeat(40));
        assert!(long.len() <= 64 && !long.ends_with('-'), "{long}");
        for t in [
            "Local models vs Claude (1 Dec 2026)",
            "0xBTC",
            "Ünïcødé",
            &"x".repeat(300),
        ] {
            crate::store::check_ref_name(&ref_for(t)).unwrap();
        }
        assert_eq!(check_title("  Orchard  ").unwrap(), "Orchard");
        assert!(check_title(" ").is_err());
        assert!(check_title("two\nlines").is_err());
        assert!(check_title(&"x".repeat(201)).is_err());
        let f = read(br#"{"graph": {"id": "only-an-id", "label": "  "}}"#).unwrap();
        assert_eq!(f.title(), "only-an-id");
        assert_eq!(read(br#"{"graph": {}}"#).unwrap().title(), "A JSON Graph");
    }
}
