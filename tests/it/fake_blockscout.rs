//! A fake Blockscout API v2 serving one ERC-20 token: its info, holders and transfers, 50 to a
//! page with the same `next_page_params` shapes the real one sends, and a record of every
//! User-Agent it was sent.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

pub struct Explorer {
    pub address: String,
    pub token: Value,
    pub holders: Vec<Value>,
    pub transfers: Vec<Value>,
    pub agents: Vec<String>,
    pub pages: usize,
}

pub type Shared = Arc<Mutex<Explorer>>;

const PAGE: usize = 50;

/// Starts it; returns the API's base URL (`…/api/v2`) and a handle to look inside.
pub async fn serve(e: Explorer) -> (String, Shared) {
    let shared = Arc::new(Mutex::new(e));
    let app = Router::new()
        .route("/api/v2/tokens/{address}", get(token))
        .route("/api/v2/tokens/{address}/holders", get(holders))
        .route("/api/v2/tokens/{address}/transfers", get(transfers))
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api/v2", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, shared)
}

fn note(e: &mut Explorer, h: &HeaderMap) {
    let ua = h
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    e.agents.push(ua.to_string());
}

async fn token(
    State(e): State<Shared>,
    Path(a): Path<String>,
    h: HeaderMap,
) -> (StatusCode, Json<Value>) {
    let mut e = e.lock().unwrap();
    note(&mut e, &h);
    if !a.eq_ignore_ascii_case(&e.address) {
        return (StatusCode::NOT_FOUND, Json(json!({"message": "Not found"})));
    }
    (StatusCode::OK, Json(e.token.clone()))
}

async fn holders(
    State(e): State<Shared>,
    Path(_): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Json<Value> {
    let mut e = e.lock().unwrap();
    note(&mut e, &h);
    e.pages += 1;
    // The real cursor: the last holder's value and address.
    let start = match (q.get("value"), q.get("address_hash")) {
        (Some(v), Some(a)) => e
            .holders
            .iter()
            .position(|x| {
                x["value"] == *v
                    && x["address"]["hash"]
                        .as_str()
                        .unwrap()
                        .eq_ignore_ascii_case(a)
            })
            .map_or(e.holders.len(), |i| i + 1),
        _ => 0,
    };
    let items: Vec<Value> = e.holders.iter().skip(start).take(PAGE).cloned().collect();
    let next = (start + PAGE < e.holders.len()).then(|| {
        let last = items.last().unwrap();
        json!({"value": last["value"], "address_hash": last["address"]["hash"].as_str().unwrap().to_lowercase()})
    });
    Json(json!({"items": items, "next_page_params": next}))
}

async fn transfers(
    State(e): State<Shared>,
    Path(_): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Json<Value> {
    let mut e = e.lock().unwrap();
    note(&mut e, &h);
    e.pages += 1;
    // The real cursor: the last transfer's block number and log index.
    let start = match (q.get("block_number"), q.get("index")) {
        (Some(b), Some(i)) => e
            .transfers
            .iter()
            .position(|x| {
                x["block_number"].as_u64().map(|n| n.to_string()).as_ref() == Some(b)
                    && x["log_index"].as_u64().map(|n| n.to_string()).as_ref() == Some(i)
            })
            .map_or(e.transfers.len(), |k| k + 1),
        _ => 0,
    };
    let items: Vec<Value> = e.transfers.iter().skip(start).take(PAGE).cloned().collect();
    let next = (start + PAGE < e.transfers.len()).then(|| {
        let last = items.last().unwrap();
        json!({"block_number": last["block_number"], "index": last["log_index"]})
    });
    Json(json!({"items": items, "next_page_params": next}))
}

/// An address as Blockscout describes one.
pub fn account(
    hash: &str,
    contract: bool,
    ens: Option<&str>,
    name_tag: Option<&str>,
    exchange: bool,
) -> Value {
    let mut tags = Vec::new();
    if let Some(n) = name_tag {
        tags.push(json!({"tagType": "name", "name": n, "ordinal": 10, "slug": n.to_lowercase().replace(' ', "-")}));
    }
    if exchange {
        tags.push(
            json!({"tagType": "generic", "name": "Exchange", "ordinal": 0, "slug": "exchange"}),
        );
    }
    json!({
        "hash": hash,
        "is_contract": contract,
        "is_scam": false,
        "ens_domain_name": ens,
        "name": if contract { Some("SomePool") } else { None },
        "metadata": if tags.is_empty() { Value::Null } else { json!({"tags": tags}) },
    })
}
