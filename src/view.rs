//! The viewer: one self-contained page (`viewer.html`: vanilla JS, no build step) with a version's
//! data inlined. It is written to a file, or served on 127.0.0.1 only: nothing listens on the
//! network, so no firewall prompt appears and no one else can reach it.

use std::path::PathBuf;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use serde_json::{Value, json};

use crate::network::Network;
use crate::store::{Anchor, Store};
use crate::{Context, Result, canon, time, zen};

fn anchor_json(a: &Anchor) -> Value {
    let url = Network::by_name(&a.network)
        .map(|n| n.tx_url(a.head()))
        .unwrap_or_default();
    json!({"network": a.network, "mode": a.mode, "head": a.head(), "txs": a.txs, "block": a.block, "url": url})
}

const PAGE: &str = include_str!("viewer.html");
const SLOT: &str = "__MYCYLIC_DATA__";

/// The viewer page for one version, with everything it needs inside it.
///
/// A `public` page is for the web, by the owner's choice: it leaves out the ref (a name on this
/// Mac), says nothing about being private and gives no commands, and its Mycylic mark links to
/// Mycylic's home. Only the page changes: the version inside it is the same.
pub fn page(
    store: &Store,
    hash: &str,
    name: Option<&str>,
    served: bool,
    public: bool,
) -> Result<String> {
    let bytes = store.bytes(hash)?;
    let version: Value = serde_json::from_slice(&bytes)?;
    let anchors: Vec<Value> = store.anchors(hash)?.iter().map(anchor_json).collect();
    // For a zen: where `mycylic anchor` put its newest version's hash.
    let outside: Vec<Value> = match version["source"]["head"].as_str() {
        Some(head) if version["source"]["kind"] == zen::KIND && canon::is_digest(head) => store
            .outside_anchors(head)?
            .iter()
            .map(anchor_json)
            .collect(),
        _ => Vec::new(),
    };
    let history: Vec<Value> = store
        .history(hash, 30)?
        .iter()
        .map(|s| json!({"hash": s.hash, "created": s.created, "nodes": s.nodes, "edges": s.edges, "changes": s.changes.map(|c| c.to_string())}))
        .collect();
    let data = json!({
        "hash": hash,
        "ref": if public { None } else { name },
        "public": public,
        "home": env!("CARGO_PKG_REPOSITORY"),
        "version": version,
        "anchors": anchors,
        "outside": outside,
        "history": history,
        "served": served,
        "built": time::now_rfc3339(),
        "explorers": {"eth": "https://eth.blockscout.com", "base": "https://base.blockscout.com"},
    });
    Ok(PAGE.replacen(SLOT, &script_safe(&serde_json::to_string(&data)?), 1))
}

/// JSON that can sit inside `<script>`: `<`, `>` and `&` only ever occur inside JSON strings, where
/// `<` and its kin mean the same, so no label can close the script or open a comment.
fn script_safe(json: &str) -> String {
    json.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

#[derive(Clone)]
struct Served {
    cwd: PathBuf,
    spec: Option<String>,
}

/// Serves `/` (the version `spec` names, looked up again on every load, so a new `mycylic token`
/// run shows on reload) and `/v/<hash>` (any version in the store).
pub fn router(cwd: PathBuf, spec: Option<String>) -> Router {
    Router::new()
        .route("/", get(root))
        .route("/v/{hash}", get(one))
        .with_state(Served { cwd, spec })
}

async fn root(State(s): State<Served>) -> Response {
    let store = Store::at(&s.cwd);
    respond(store.resolve(s.spec.as_deref()).and_then(|(h, name)| {
        let name = name.or_else(|| store.head().ok().flatten());
        page(&store, &h, name.as_deref(), true, false)
    }))
}

async fn one(State(s): State<Served>, Path(hash): Path<String>) -> Response {
    let store = Store::at(&s.cwd);
    respond(
        store
            .resolve(Some(&hash))
            .and_then(|(h, _)| page(&store, &h, None, true, false)),
    )
}

fn respond(r: Result<String>) -> Response {
    match r {
        Ok(html) => Html(html).into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Html(format!(
                "<!doctype html><meta charset=utf-8><title>Mycylic</title><p style=\"font:14px system-ui;margin:2em\">{}</p>",
                escape(&e.to_string())
            )),
        )
            .into_response(),
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Binds 127.0.0.1 only.
pub async fn bind(port: u16) -> Result<tokio::net::TcpListener> {
    tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .context(|| {
            format!("listening on 127.0.0.1:{port} (is another viewer running? try --port)")
        })
}

pub async fn serve(listener: tokio::net::TcpListener, app: Router) -> Result<()> {
    axum::serve(listener, app)
        .await
        .context(|| "serving the viewer")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_cannot_break_out_of_its_script() {
        let s = script_safe(r#"{"label":"</script><script>alert(1)</script> & <!--"}"#);
        assert!(!s.contains('<') && !s.contains('>') && !s.contains('&'));
        let back: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(back["label"], "</script><script>alert(1)</script> & <!--");
    }

    #[test]
    fn the_page_has_one_slot() {
        assert_eq!(PAGE.matches(SLOT).count(), 1);
    }
}
