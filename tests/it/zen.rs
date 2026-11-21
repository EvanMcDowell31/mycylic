//! `import irie-zen` from a file, from stdin and from Irie (a fake one: never anyone's real zen),
//! what it refuses, and how a zen's graph may go on-chain: as a hash only.

use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;

use crate::common::{Dirs, run};
use crate::fake_rpc::{self, Chain};

const EXPORT: &[u8] = include_bytes!("fixtures/irie-zen-export.jsonl");
const HEAD: &[u8] = include_bytes!("fixtures/irie-zen-head.json");
/// The fixture's newest version, from `shasum -a 512`.
const NEWEST: &str = "sha512:521c2c82014e805f6c00054ca17b7b5a36ce347afbe335f59a1e3f7249bc62ff95a49b3ae8110bbaea76d720ce01925c8459ef043889fb31939f597149e8f8d9";

/// The fixture's first `n` versions, as an export.
fn first(n: usize) -> Vec<u8> {
    EXPORT
        .split_inclusive(|&b| b == b'\n')
        .take(n)
        .flatten()
        .copied()
        .collect()
}

/// A stand-in for Irie: a script that answers the two commands the import runs.
fn fake_irie(d: &Dirs, head: &[u8], export: &[u8]) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = d.env.config_dir.with_file_name("fake-irie");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("head.json"), head).unwrap();
    std::fs::write(dir.join("export.jsonl"), export).unwrap();
    let script = dir.join("irie");
    std::fs::write(
        &script,
        r#"#!/bin/sh
here=$(dirname "$0")
case "$*" in
  "ctl zen log -n 1 --json") exec cat "$here/head.json" ;;
  "ctl zen export") exec cat "$here/export.jsonl" ;;
  *) echo "fake irie: unexpected arguments: $*" >&2; exit 2 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

#[tokio::test]
async fn imports_a_file_once() {
    let d = Dirs::new("zen-file");
    std::fs::write(d.env.cwd.join("zen.jsonl"), EXPORT).unwrap();
    let out = run(&d, &["import", "irie-zen", "zen.jsonl"]).await.unwrap();
    assert!(
        out.starts_with("Irie's zen, 7 versions, 4 states · 4 nodes · 5 edges\n"),
        "{out}"
    );
    assert!(out.contains(&format!("mycylic anchor {NEWEST}")), "{out}");
    let (hash, name) = d.store().resolve(None).unwrap();
    assert_eq!(name.as_deref(), Some("irie-zen"), "HEAD moves to the zen");
    let v = d.store().get(&hash).unwrap();
    assert_eq!(v.source["head"], NEWEST);
    assert_eq!(v.created, "2026-11-20T10:00:00Z");

    let again = run(&d, &["import", "irie-zen", "zen.jsonl"]).await.unwrap();
    assert!(
        again.starts_with("irie-zen already holds zen up to"),
        "{again}"
    );
    assert_eq!(d.store().resolve(None).unwrap().0, hash, "no new version");

    let log = run(&d, &["log"]).await.unwrap();
    assert!(log.contains("Irie's zen, 7 versions, 4 states"), "{log}");
}

#[tokio::test]
async fn grows_with_zen_and_never_goes_back() {
    let d = Dirs::new("zen-grow");
    std::fs::write(d.env.cwd.join("early.jsonl"), first(4)).unwrap();
    std::fs::write(d.env.cwd.join("now.jsonl"), EXPORT).unwrap();
    std::fs::write(d.env.cwd.join("old.jsonl"), first(2)).unwrap();
    run(&d, &["import", "irie-zen", "early.jsonl"])
        .await
        .unwrap();
    let early = d.store().resolve(None).unwrap().0;
    let out = run(&d, &["import", "irie-zen", "now.jsonl"]).await.unwrap();
    assert!(out.contains(&format!("after {}", &early[..10])), "{out}");
    let now = d.store().resolve(None).unwrap().0;
    assert_eq!(
        d.store().get(&now).unwrap().parent.as_deref(),
        Some(early.as_str())
    );
    let err = run(&d, &["import", "irie-zen", "old.jsonl"])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("already holds versions after it"), "{err}");
    assert_eq!(d.store().resolve(None).unwrap().0, now);
}

#[tokio::test]
async fn a_broken_export_imports_nothing() {
    let d = Dirs::new("zen-broken");
    // Version 2's text size changed: line 3 no longer names the line before.
    let bad = String::from_utf8(EXPORT.to_vec()).unwrap().replacen(
        "\"text_size\":16",
        "\"text_size\":17",
        1,
    );
    std::fs::write(d.env.cwd.join("bad.jsonl"), bad).unwrap();
    let err = run(&d, &["import", "irie-zen", "bad.jsonl"])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.starts_with("line 3 names the parent"), "{err}");
    assert!(d.store().refs().unwrap().is_empty());

    let err = run(&d, &["import", "notes"]).await.unwrap_err().to_string();
    assert!(err.contains("imports irie-zen"), "{err}");
}

#[tokio::test]
async fn reads_from_irie() {
    let mut d = Dirs::new("zen-irie");
    d.env.irie = Some(fake_irie(&d, HEAD, EXPORT));
    let out = run(&d, &["import", "irie-zen"]).await.unwrap();
    assert!(out.contains("7 versions"), "{out}");

    // An export cut short of the newest version Irie lists is refused whole.
    let mut d = Dirs::new("zen-irie-short");
    d.env.irie = Some(fake_irie(&d, HEAD, &first(6)));
    let err = run(&d, &["import", "irie-zen"])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("doesn't hold it"), "{err}");
    assert!(d.store().refs().unwrap().is_empty());
}

#[tokio::test]
async fn says_what_irie_said_when_it_fails() {
    let mut d = Dirs::new("zen-irie-fails");
    let script = fake_irie(&d, HEAD, EXPORT);
    std::fs::write(
        &script,
        "#!/bin/sh\necho 'the vault is locked' >&2\nexit 3\n",
    )
    .unwrap();
    d.env.irie = Some(script);
    let err = run(&d, &["import", "irie-zen"])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("the vault is locked"), "{err}");

    d.env.irie = None;
    let err = run(&d, &["import", "irie-zen"])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("can't find Irie"), "{err}");
}

/// The real binary, with an export piped in.
#[test]
fn reads_an_export_on_stdin() {
    let d = Dirs::new("zen-stdin");
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_mycylic"))
        .args(["import", "irie-zen", "-"])
        .current_dir(&d.env.cwd)
        .env("MYCYLIC_CONFIG_DIR", &d.env.config_dir)
        // Were the import to run Irie instead of reading stdin, this would fail it.
        .env("IRIE_BIN", "/usr/bin/false")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(EXPORT).unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8(o.stdout).unwrap();
    assert!(out.contains("Irie's zen, 7 versions"), "{out}");
}

#[tokio::test]
async fn a_zen_goes_on_chain_only_as_a_hash() {
    let (url, chain) = fake_rpc::serve(Chain::new(84_532)).await;
    let d = Dirs::new("zen-publish");
    std::fs::write(d.env.cwd.join("zen.jsonl"), EXPORT).unwrap();
    run(&d, &["import", "irie-zen", "zen.jsonl"]).await.unwrap();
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
        !data.windows(4).any(|w| w == b"zen\""),
        "no zen in the calldata"
    );
}
