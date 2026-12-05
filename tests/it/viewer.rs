//! The viewer: served on 127.0.0.1, written to a file, and driven headless in Playwright's
//! headless_shell, which opens no window.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::common::{Dirs, put_synthetic, run};
use crate::fake_rpc::{self, Chain};

/// Forces reduced motion before the page's own script runs, so every camera move is instant.
const BEFORE: &str = r#"(function () {
  window.__errors = [];
  window.addEventListener("error", (e) => window.__errors.push(String(e.message)));
  window.addEventListener("unhandledrejection", (e) => window.__errors.push(String(e.reason)));
  const real = window.matchMedia.bind(window);
  window.matchMedia = (q) => (q.includes("prefers-reduced-motion")
    ? { matches: true, media: q, onchange: null, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent() { return false; } }
    : real(q));
})();"#;
const SELFTEST: &str = include_str!("viewer_selftest.js");

/// The newest headless shell Playwright installed. Build 1255 moved it from
/// `chrome-mac/headless_shell` to `chrome-headless-shell-mac-arm64/chrome-headless-shell`.
fn headless_shell() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("HEADLESS_SHELL") {
        return Some(PathBuf::from(p));
    }
    let cache = PathBuf::from(std::env::var_os("HOME")?).join("Library/Caches/ms-playwright");
    let mut dirs: Vec<(u32, String)> = std::fs::read_dir(&cache)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter_map(|n| {
            let build = n.strip_prefix("chromium_headless_shell-")?.parse().ok()?;
            Some((build, n))
        })
        .collect();
    dirs.sort();
    dirs.iter().rev().find_map(|(_, dir)| {
        [
            "chrome-headless-shell-mac-arm64/chrome-headless-shell",
            "chrome-headless-shell-mac-x64/chrome-headless-shell",
            "chrome-mac/headless_shell",
        ]
        .iter()
        .map(|rel| cache.join(dir).join(rel))
        .find(|p| p.is_file())
    })
}

#[tokio::test]
async fn writes_a_page_that_needs_nothing_else() {
    let d = Dirs::new("view-out");
    let hash = put_synthetic(&d, "eth-syn", 50, 40);
    let out = run(&d, &["view", "--out", "graph.html"]).await.unwrap();
    assert!(out.contains("graph.html"), "{out}");
    let html = std::fs::read_to_string(d.env.cwd.join("graph.html")).unwrap();
    assert!(html.contains(&hash));
    assert!(!html.contains("__MYCYLIC_DATA__"));
    for outside in ["src=\"http", "href=\"http://", "<link rel=\"stylesheet\""] {
        assert!(
            !html.contains(outside),
            "the page loads nothing from elsewhere: {outside}"
        );
    }
}

#[tokio::test]
async fn a_page_for_the_web_is_written_only_to_a_file() {
    let d = Dirs::new("view-public");
    put_synthetic(&d, "eth-syn", 20, 10);
    let e = run(&d, &["view", "--public"])
        .await
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("--public is for a page written with --out"),
        "{e}"
    );
    let out = run(&d, &["view", "--out", "web.html", "--public"])
        .await
        .unwrap();
    assert!(out.contains("for the web"), "{out}");
    let html = std::fs::read_to_string(d.env.cwd.join("web.html")).unwrap();
    assert!(html.contains("\"public\":true") && !html.contains("\"ref\":\"eth-syn\""));
}

#[tokio::test]
async fn serves_on_this_mac_only() {
    let d = Dirs::new("view-serve");
    let first = put_synthetic(&d, "eth-syn", 30, 20);
    let listener = mycylic::view::bind(0).await.unwrap();
    let addr = listener.local_addr().unwrap();
    assert!(addr.ip().is_loopback(), "{addr}");
    tokio::spawn(mycylic::view::serve(
        listener,
        mycylic::view::router(d.env.cwd.clone(), None),
    ));
    let _ = rustls::crypto::ring::default_provider().install_default();
    let get = |path: &str| {
        let url = format!("http://{addr}{path}");
        async move {
            let r = reqwest::get(&url).await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    let (status, body) = get("/").await;
    assert_eq!(status, 200);
    assert!(body.contains(&first));

    // A new version under the same ref shows on reload.
    let second = put_synthetic(&d, "eth-syn", 31, 20);
    assert_ne!(first, second);
    assert!(get("/").await.1.contains(&second));
    let (status, body) = get(&format!("/v/{}", &first[..12])).await;
    assert_eq!(status, 200);
    assert!(body.contains(&first));
    let (status, body) = get("/v/0xabcdef0123").await;
    assert_eq!(status, 404);
    assert!(body.contains("no version starts with"), "{body}");
}

/// Runs the self-test in a page at a window size; returns what held and what failed.
async fn selftest(
    shell: &Path,
    d: &Dirs,
    page: String,
    size: &str,
    profile: &str,
) -> (Vec<String>, Vec<String>) {
    let file = d.env.cwd.join(format!("{profile}.html"));
    let page = page
        .replacen("<head>", &format!("<head><script>{BEFORE}</script>"), 1)
        .replacen("</body>", &format!("<script>{SELFTEST}</script></body>"), 1);
    std::fs::write(&file, page).unwrap();
    let mut cmd = tokio::process::Command::new(shell);
    cmd.args([
        "--headless",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        "--hide-scrollbars",
        "--virtual-time-budget=30000",
        "--dump-dom",
    ])
    .arg(format!("--window-size={size}"))
    .arg(format!(
        "--user-data-dir={}",
        d.env.cwd.join(profile).display()
    ))
    .arg(format!("file://{}", file.display()))
    .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(120), cmd.output())
        .await
        .expect("headless_shell took over two minutes")
        .unwrap();
    let dom = String::from_utf8_lossy(&out.stdout);
    let Some(start) = dom.rfind("<pre id=\"selftest\">") else {
        panic!(
            "the self-test wrote nothing at {size}; stderr: {}",
            String::from_utf8_lossy(&out.stderr)
                .chars()
                .take(2000)
                .collect::<String>()
        );
    };
    let rest = &dom[start + "<pre id=\"selftest\">".len()..];
    let json = rest[..rest.find("</pre>").unwrap()]
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    let result: serde_json::Value = serde_json::from_str(&json).unwrap();
    let list = |k: &str| -> Vec<String> {
        result[k]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap_or_default().to_string())
            .collect()
    };
    let (ok, fail) = (list("ok"), list("fail"));
    for f in &fail {
        eprintln!("FAIL at {size} ({profile}): {f}");
    }
    eprintln!("{} checks held at {size} ({profile})", ok.len());
    assert!(ok.len() >= 20, "only {} checks ran at {size}", ok.len());
    (ok, fail)
}

#[tokio::test]
async fn the_viewer_works_headless() {
    let Some(shell) = headless_shell() else {
        eprintln!("skipped: Playwright's headless_shell is not installed here");
        return;
    };
    let d = Dirs::new("view-headless");
    let hash = put_synthetic(&d, "eth-syn", 300, 160);
    // The desktop run sees a version that isn't on-chain; the phone run sees it after a publish.
    let local = mycylic::view::page(&d.store(), &hash, Some("eth-syn"), false, false).unwrap();
    let (url, _chain) = fake_rpc::serve(Chain::new(84_532)).await;
    run(&d, &["address"]).await.unwrap();
    run(&d, &["publish", "--rpc", &url]).await.unwrap();
    let published = mycylic::view::page(&d.store(), &hash, Some("eth-syn"), false, false).unwrap();
    let mut failed = 0;
    for (size, profile, page) in [
        ("1280,800", "desktop", local),
        ("390,844", "phone", published),
    ] {
        failed += selftest(&shell, &d, page, size, profile).await.1.len();
    }
    assert_eq!(failed, 0, "viewer checks failed");
}

/// Irie's zen, made up: on a desktop before its head is anchored, and on a phone after.
#[tokio::test]
async fn the_zen_viewer_works_headless() {
    let Some(shell) = headless_shell() else {
        eprintln!("skipped: Playwright's headless_shell is not installed here");
        return;
    };
    let d = Dirs::new("view-zen");
    std::fs::write(
        d.env.cwd.join("zen.jsonl"),
        include_bytes!("fixtures/irie-zen-export.jsonl"),
    )
    .unwrap();
    run(&d, &["import", "irie-zen", "zen.jsonl"]).await.unwrap();
    let (hash, _) = d.store().resolve(None).unwrap();
    let private = mycylic::view::page(&d.store(), &hash, Some("irie-zen"), false, false).unwrap();
    let (url, _chain) = fake_rpc::serve(Chain::new(84_532)).await;
    run(&d, &["address"]).await.unwrap();
    let head = d.store().get(&hash).unwrap().source["head"]
        .as_str()
        .unwrap()
        .to_string();
    run(&d, &["anchor", &head, "--rpc", &url]).await.unwrap();
    let anchored = mycylic::view::page(&d.store(), &hash, Some("irie-zen"), false, false).unwrap();
    assert!(anchored.contains("\"mode\":\"outside\""));
    let mut failed = 0;
    for (size, profile, page) in [
        ("1280,800", "zen-desktop", private),
        ("390,844", "zen-phone", anchored),
    ] {
        let (ok, fail) = selftest(&shell, &d, page, size, profile).await;
        assert!(
            ok.iter().any(|c| c.contains("accent colour")),
            "the zen checks ran at {size}"
        );
        failed += fail.len();
    }
    assert_eq!(failed, 0, "zen viewer checks failed");
}

/// A JSON Graph file, made up: on a desktop while private, as a page for the web, and on a phone
/// once its hash is on-chain.
#[tokio::test]
async fn the_json_graph_viewer_works_headless() {
    let Some(shell) = headless_shell() else {
        eprintln!("skipped: Playwright's headless_shell is not installed here");
        return;
    };
    let d = Dirs::new("view-jgf");
    std::fs::write(
        d.env.cwd.join("valley.json"),
        include_bytes!("fixtures/json-graph.json"),
    )
    .unwrap();
    run(&d, &["import", "jgf", "valley.json", "--name", "valley"])
        .await
        .unwrap();
    // A second version, kept as only what changed, so the overview lists two.
    let grown = String::from_utf8(include_bytes!("fixtures/json-graph.json").to_vec())
        .unwrap()
        .replace("\"people\": 880", "\"people\": 881");
    std::fs::write(d.env.cwd.join("valley.json"), grown).unwrap();
    run(&d, &["import", "jgf", "valley.json", "--name", "valley"])
        .await
        .unwrap();
    let (hash, _) = d.store().resolve(None).unwrap();
    let private = mycylic::view::page(&d.store(), &hash, Some("valley"), false, false).unwrap();
    // The same version as a page for the web: no ref, nothing private, and a link home.
    let public = mycylic::view::page(&d.store(), &hash, Some("valley"), false, true).unwrap();
    assert!(public.contains("\"public\":true") && public.contains("\"ref\":null"));
    assert!(public.contains("\"home\":\"https://github.com/EvanMcDowell31/mycylic\""));
    assert!(private.contains("\"changes\":\"1 node changed\""));
    assert!(
        !private.contains("</script><b>"),
        "a label can't close the page's script"
    );
    let (url, _chain) = fake_rpc::serve(Chain::new(84_532)).await;
    run(&d, &["address"]).await.unwrap();
    run(&d, &["publish", "--hash-only", "--rpc", &url])
        .await
        .unwrap();
    let anchored = mycylic::view::page(&d.store(), &hash, Some("valley"), false, false).unwrap();
    let mut failed = 0;
    for (size, profile, page) in [
        ("1280,800", "jgf-desktop", private),
        ("390,844", "jgf-phone", anchored),
        ("1280,800", "jgf-public", public),
    ] {
        let (ok, fail) = selftest(&shell, &d, page, size, profile).await;
        for want in [
            "a tie in the panel walks to the node at its other end",
            "a label with < > & shows as text",
            "a landmark is drawn in its kind's colour",
            "the overview lists each version with what it changed",
        ] {
            assert!(ok.iter().any(|c| c == want), "{want}, at {size}");
        }
        let public = profile == "jgf-public";
        for want in [
            "a page for the web says nothing private",
            "…and its mark links Mycylic's home",
            "a page for the web's badge says only that it is not on-chain",
        ] {
            assert_eq!(ok.iter().any(|c| c == want), public, "{want}, {profile}");
        }
        let private = profile == "jgf-desktop";
        for want in [
            "the badge says the graph is private",
            "the overview says only its hash may go on-chain",
        ] {
            assert_eq!(ok.iter().any(|c| c == want), private, "{want}, {profile}");
        }
        failed += fail.len();
    }
    assert_eq!(failed, 0, "JSON Graph viewer checks failed");
}
