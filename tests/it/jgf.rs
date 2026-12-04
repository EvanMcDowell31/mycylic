//! `import jgf`: a JSON Graph file made up for these tests (never anyone's real graph), what is
//! kept of it, what is refused, and how its graph may go on-chain: as a hash only.

use std::io::Write;
use std::process::Stdio;

use serde_json::Value;

use crate::common::{Dirs, run};
use crate::fake_rpc::{self, Chain};

const FILE: &[u8] = include_bytes!("fixtures/json-graph.json");
const TITLE: &str = "A made-up valley (1 Dec 2026)";
const REF: &str = "a-made-up-valley-1-dec-2026";

/// Whether two JSON values say the same, numbers compared as the doubles they are: canonical JSON
/// writes `38.0` as `38`.
fn same_json(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_json(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| same_json(v, w)))
        }
        _ => a == b,
    }
}

/// A tie as text, for comparing lists of ties in any order.
fn tie(from: &str, to: &str, relation: &Value, label: &Value, metadata: &Value) -> String {
    format!("{from} → {to} | {relation} | {label} | {metadata}")
}

#[tokio::test]
async fn keeps_every_node_and_edge() {
    let d = Dirs::new("jgf-file");
    std::fs::write(d.env.cwd.join("valley.json"), FILE).unwrap();
    let out = run(&d, &["import", "jgf", "valley.json", "--title", TITLE])
        .await
        .unwrap();
    assert!(
        out.starts_with(&format!(
            "{TITLE}, a JSON Graph file · 14 nodes · 24 edges\nversion 0x"
        )),
        "{out}"
    );
    assert!(out.contains(&format!("({REF})")), "{out}");
    assert!(
        out.contains(&format!("see it: mycylic view {REF}")),
        "{out}"
    );
    let (hash, name) = d.store().resolve(None).unwrap();
    assert_eq!(name.as_deref(), Some(REF), "HEAD moves to the new graph");
    let v = d.store().get(&hash).unwrap();
    assert_eq!(v.source["title"], TITLE);
    assert_eq!(v.source["private"], true);
    assert_eq!(
        v.source["file"],
        mycylic::canon::digest(FILE),
        "the file's SHA-512"
    );

    let given: Value = serde_json::from_slice(FILE).unwrap();
    let g = &given["graph"];
    for k in ["id", "type", "label", "directed", "metadata"] {
        assert!(same_json(&v.source["graph"][k], &g[k]), "graph {k}");
    }
    let nodes = g["nodes"].as_object().unwrap();
    assert_eq!(v.nodes.len(), nodes.len());
    for (id, n) in nodes {
        let kept = v.nodes.iter().find(|x| &x.id == id).unwrap();
        assert_eq!(kept.label, n["label"].as_str().unwrap_or(id), "{id}");
        assert!(
            same_json(
                kept.metadata.as_ref().unwrap_or(&Value::Null),
                &n["metadata"]
            ),
            "{id}"
        );
    }
    assert_eq!(
        v.nodes
            .iter()
            .find(|n| n.id == "bridge-iron")
            .unwrap()
            .metadata
            .as_ref()
            .unwrap()["span_m"],
        38,
        "38.0 is kept as the number it is"
    );
    let mut want: Vec<String> = g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let s = |k: &str| e[k].as_str().unwrap().to_string();
            let m = e.get("metadata").cloned().unwrap_or(Value::Null);
            tie(&s("source"), &s("target"), &e["relation"], &e["label"], &m)
        })
        .collect();
    let mut got: Vec<String> = v
        .edges
        .iter()
        .map(|e| {
            let text = |o: &Option<String>| o.clone().map(Value::String).unwrap_or(Value::Null);
            let m = e.metadata.clone().unwrap_or(Value::Null);
            tie(&e.from, &e.to, &text(&e.relation), &text(&e.label), &m)
        })
        .collect();
    want.sort();
    got.sort();
    assert_eq!(got.len(), 24);
    // The fixture's numbers are all written as canonical JSON writes them, but 38.0.
    assert_eq!(got, want);

    // The same file again changes nothing.
    let again = run(&d, &["import", "jgf", "valley.json", "--title", TITLE])
        .await
        .unwrap();
    assert!(
        again.starts_with(&format!("{REF} already holds this graph: nothing changed")),
        "{again}"
    );
    assert_eq!(d.store().resolve(None).unwrap().0, hash, "no new version");
    let log = run(&d, &["log"]).await.unwrap();
    assert!(
        log.contains(&format!("24 edges · {TITLE}, a JSON Graph file")),
        "{log}"
    );
}

#[tokio::test]
async fn a_changed_file_follows_the_last_version() {
    let d = Dirs::new("jgf-grow");
    std::fs::write(d.env.cwd.join("valley.json"), FILE).unwrap();
    // No --title: the graph's own label names it.
    let out = run(&d, &["import", "jgf", "valley.json"]).await.unwrap();
    assert!(
        out.starts_with("A made-up river valley, a JSON Graph file"),
        "{out}"
    );
    let first = d
        .store()
        .get_ref("a-made-up-river-valley")
        .unwrap()
        .unwrap();

    let changed = String::from_utf8(FILE.to_vec())
        .unwrap()
        .replace("\"people\": 880", "\"people\": 881");
    std::fs::write(d.env.cwd.join("valley.json"), changed).unwrap();
    let out = run(&d, &["import", "jgf", "valley.json"]).await.unwrap();
    assert!(out.contains(&format!("after {}", &first[..10])), "{out}");
    assert!(out.contains("\n  what changed: 1 node changed\n"), "{out}");
    let now = d.store().resolve(None).unwrap().0;
    assert_eq!(
        d.store().get(&now).unwrap().parent.as_deref(),
        Some(first.as_str())
    );
    // The new version is kept as only what changed, and reads back whole.
    let objects = d.store().root().join("objects");
    assert!(objects.join(format!("{now}.delta.json")).is_file());
    assert!(!objects.join(format!("{now}.json")).exists());
    assert_eq!(
        mycylic::canon::hash_hex(&d.store().bytes(&now).unwrap()),
        now
    );
    let log = run(&d, &["log"]).await.unwrap();
    assert_eq!(log.matches("version 0x").count(), 2, "{log}");
    assert_eq!(
        log.matches("what changed: 1 node changed").count(),
        1,
        "{log}"
    );

    // --name puts it elsewhere, and --title renames it.
    run(
        &d,
        &[
            "import",
            "jgf",
            "valley.json",
            "--name",
            "valley",
            "--title",
            "Valley",
        ],
    )
    .await
    .unwrap();
    let v = d
        .store()
        .get(&d.store().get_ref("valley").unwrap().unwrap())
        .unwrap();
    assert_eq!(v.source["title"], "Valley");
}

/// What another tool runs to keep a graph in step with its file: HEAD stays where the owner left it.
#[tokio::test]
async fn keep_head_leaves_head_alone() {
    let d = Dirs::new("jgf-keep-head");
    std::fs::write(d.env.cwd.join("valley.json"), FILE).unwrap();
    let keep = [
        "import",
        "jgf",
        "valley.json",
        "--name",
        "valley",
        "--keep-head",
    ];
    run(&d, &keep).await.unwrap();
    assert_eq!(
        d.store().head().unwrap(),
        None,
        "a first import with --keep-head sets no HEAD"
    );
    crate::common::put_synthetic(&d, "eth-syn", 10, 8);
    let changed = String::from_utf8(FILE.to_vec())
        .unwrap()
        .replace("\"people\": 880", "\"people\": 881");
    std::fs::write(d.env.cwd.join("valley.json"), changed).unwrap();
    let out = run(&d, &keep).await.unwrap();
    assert!(out.contains("what changed: 1 node changed"), "{out}");
    let again = run(&d, &keep).await.unwrap();
    assert!(again.contains("nothing changed"), "{again}");
    assert_eq!(d.store().head().unwrap().as_deref(), Some("eth-syn"));
    assert_eq!(
        d.store()
            .history(&d.store().get_ref("valley").unwrap().unwrap(), 9)
            .unwrap()
            .len(),
        2
    );
}

/// Several imports of one graph at once, each from its own process: they take turns, so every
/// version follows the one before and none is lost off the side of the history.
#[test]
fn imports_at_once_take_turns() {
    let d = Dirs::new("jgf-at-once");
    let text = String::from_utf8(FILE.to_vec()).unwrap();
    let n = 6;
    let children: Vec<_> = (0..n)
        .map(|i| {
            let file = d.env.cwd.join(format!("valley-{i}.json"));
            std::fs::write(
                &file,
                text.replace("\"people\": 880", &format!("\"people\": {}", 900 + i)),
            )
            .unwrap();
            std::process::Command::new(env!("CARGO_BIN_EXE_mycylic"))
                .args(["import", "jgf"])
                .arg(&file)
                .args(["--name", "valley", "--keep-head"])
                .current_dir(&d.env.cwd)
                .env("MYCYLIC_CONFIG_DIR", &d.env.config_dir)
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for c in children {
        let o = c.wait_with_output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let s = d.store();
    let history = s
        .history(&s.get_ref("valley").unwrap().unwrap(), usize::MAX)
        .unwrap();
    assert_eq!(history.len(), n, "every import is a version in one line");
    assert_eq!(history.last().unwrap().parent, None);
}

#[tokio::test]
async fn a_bad_file_imports_nothing() {
    let d = Dirs::new("jgf-bad");
    let bad = String::from_utf8(FILE.to_vec()).unwrap().replacen(
        "\"target\": \"river-brook\"",
        "\"target\": \"river-nowhere\"",
        1,
    );
    std::fs::write(d.env.cwd.join("bad.json"), bad).unwrap();
    let err = run(&d, &["import", "jgf", "bad.json"])
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.starts_with("edge 1 of 24 (spring → river-nowhere) names the node \"river-nowhere\""),
        "{err}"
    );
    let twice = String::from_utf8(FILE.to_vec()).unwrap().replacen(
        "\"kind\": \"bridge\", \"span_m\": 22.5",
        "\"kind\": \"bridge\", \"kind\": \"weir\"",
        1,
    );
    std::fs::write(d.env.cwd.join("twice.json"), twice).unwrap();
    let err = run(&d, &["import", "jgf", "twice.json"])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("the key \"kind\" appears twice"), "{err}");
    let err = run(&d, &["import", "jgf", "nowhere.json"])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.starts_with("reading "), "{err}");
    let err = run(&d, &["import", "jgf"]).await.unwrap_err().to_string();
    assert!(err.contains("needs a file"), "{err}");
    assert!(d.store().refs().unwrap().is_empty());

    // A ref that holds another kind of graph is left alone.
    std::fs::write(d.env.cwd.join("valley.json"), FILE).unwrap();
    crate::common::put_synthetic(&d, "eth-syn", 10, 8);
    let err = run(&d, &["import", "jgf", "valley.json", "--name", "eth-syn"])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("eth-syn holds SYN on eth"), "{err}");
    let err = run(&d, &["import", "irie-zen", "x.jsonl", "--title", "Zen"])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("--title names a JSON Graph import"), "{err}");
    let err = run(&d, &["import", "jgf", "valley.json", "--title", " "])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("--title needs some text"), "{err}");
}

/// The real binary, with the file piped in.
#[test]
fn reads_a_file_on_stdin() {
    let d = Dirs::new("jgf-stdin");
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_mycylic"))
        .args(["import", "jgf", "-", "--title", TITLE])
        .current_dir(&d.env.cwd)
        .env("MYCYLIC_CONFIG_DIR", &d.env.config_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(FILE).unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8(o.stdout).unwrap();
    assert!(out.contains("14 nodes · 24 edges"), "{out}");
}

#[tokio::test]
async fn goes_on_chain_only_as_a_hash() {
    let (url, chain) = fake_rpc::serve(Chain::new(84_532)).await;
    let d = Dirs::new("jgf-publish");
    std::fs::write(d.env.cwd.join("valley.json"), FILE).unwrap();
    run(&d, &["import", "jgf", "valley.json"]).await.unwrap();
    run(&d, &["address"]).await.unwrap();
    let err = run(&d, &["publish", "--rpc", &url])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("is private"), "{err}");
    assert_eq!(
        chain.lock().unwrap().raw_seen,
        0,
        "nothing reached the node"
    );

    let out = run(&d, &["publish", "--hash-only", "--rpc", &url])
        .await
        .unwrap();
    assert!(out.contains("(hash-only, 1 transaction)"), "{out}");
    let hash = d.store().resolve(None).unwrap().0;
    let a = &d.store().anchors(&hash).unwrap()[0];
    let c = chain.lock().unwrap();
    let data = &c.mined[a.head()].signed.tx.data;
    assert_eq!(
        data.len(),
        mycylic::anchor::HEADER,
        "the header and nothing else"
    );
    assert!(
        !data.windows(5).any(|w| w == b"Ashby"),
        "no graph in the calldata"
    );
}
