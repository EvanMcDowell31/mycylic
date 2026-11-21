//! A fake EVM node: JSON-RPC over axum on a random port of 127.0.0.1. It is as strict as a real
//! node about what it takes in (chain id, signature, nonce, size, gas, funds), mines each
//! transaction at once, and keeps every one, so a round trip through it proves the bytes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};

use mycylic::anchor::intrinsic_gas;
use mycylic::eth::{Address, unhex};
use mycylic::rpc::qty;
use mycylic::tx::Signed;

pub struct Mined {
    pub signed: Signed,
    pub from: Address,
    pub block: u64,
}

pub struct Chain {
    pub chain_id: u64,
    pub head: u64,
    pub base_fee: u128,
    pub tip: u128,
    /// What every address holds before it spends.
    pub funds: u128,
    pub spent: HashMap<Address, u128>,
    pub nonces: HashMap<Address, u64>,
    pub mined: HashMap<String, Mined>,
    /// Raw transactions that reached the node, taken or not.
    pub raw_seen: usize,
    /// Calldata to report for a transaction instead of what was sent: a node that lies.
    pub tamper: HashMap<String, Vec<u8>>,
    /// The read side, for token graphs on Base: logs, `eth_call` answers by (to, data), code.
    pub logs: Vec<Value>,
    pub calls: HashMap<(String, String), String>,
    pub code: HashMap<String, String>,
    /// Block timestamps, for logs that don't carry `blockTimestamp`.
    pub times: HashMap<u64, i64>,
    /// `eth_getLogs` ranges wider than this are refused, as public nodes do.
    pub max_log_range: u64,
    pub get_logs_calls: usize,
}

impl Chain {
    pub fn new(chain_id: u64) -> Chain {
        Chain {
            chain_id,
            head: 1_000,
            base_fee: 1_000_000,
            tip: 100_000,
            funds: 10u128.pow(18),
            spent: HashMap::new(),
            nonces: HashMap::new(),
            mined: HashMap::new(),
            raw_seen: 0,
            tamper: HashMap::new(),
            logs: Vec::new(),
            calls: HashMap::new(),
            code: HashMap::new(),
            times: HashMap::new(),
            max_log_range: 10_000,
            get_logs_calls: 0,
        }
    }

    fn balance(&self, a: Address) -> u128 {
        self.funds.saturating_sub(*self.spent.get(&a).unwrap_or(&0))
    }

    fn accept(&mut self, raw: &Value) -> Answer {
        self.raw_seen += 1;
        let raw = data_of(raw)?;
        if raw.len() > 128 * 1024 {
            return Err((-32000, "oversized data".into()));
        }
        let s = Signed::decode(&raw).map_err(|e| (-32000, format!("rlp: {e}")))?;
        if s.tx.chain_id != self.chain_id {
            return Err((-32000, "invalid chain id for signer".into()));
        }
        let from = s
            .sender()
            .map_err(|e| (-32000, format!("invalid sender: {e}")))?;
        let want = *self.nonces.get(&from).unwrap_or(&0);
        if s.tx.nonce != want {
            return Err((
                -32000,
                format!("nonce mismatch: next {want}, got {}", s.tx.nonce),
            ));
        }
        if s.tx.gas_limit < intrinsic_gas(&s.tx.data) {
            return Err((-32000, "intrinsic gas too low".into()));
        }
        if s.tx.gas_limit > 1 << 24 {
            return Err((-32000, "exceeds maximum per-transaction gas limit".into()));
        }
        if s.tx.max_fee_per_gas < self.base_fee {
            return Err((-32000, "max fee per gas less than block base fee".into()));
        }
        let cost = u128::from(s.tx.gas_limit) * s.tx.max_fee_per_gas + s.tx.value;
        if self.balance(from) < cost {
            return Err((-32003, "insufficient funds for gas * price + value".into()));
        }
        let price = (self.base_fee + s.tx.max_priority_fee_per_gas).min(s.tx.max_fee_per_gas);
        *self.spent.entry(from).or_default() += u128::from(intrinsic_gas(&s.tx.data)) * price;
        self.nonces.insert(from, want + 1);
        self.head += 1;
        let hash = s.hash_hex();
        self.mined.insert(
            hash.clone(),
            Mined {
                signed: s,
                from,
                block: self.head,
            },
        );
        Ok(json!(hash))
    }

    fn tx(&self, h: &Value) -> Value {
        let h = h.as_str().unwrap_or("").to_ascii_lowercase();
        let Some(m) = self.mined.get(&h) else {
            return Value::Null;
        };
        let input = self.tamper.get(&h).unwrap_or(&m.signed.tx.data);
        json!({
            "hash": h,
            "type": "0x2",
            "chainId": qty(m.signed.tx.chain_id),
            "from": m.from.lower(),
            "to": m.signed.tx.to.map(|a| a.lower()),
            "nonce": qty(m.signed.tx.nonce),
            "input": format!("0x{}", hex::encode(input)),
            "blockNumber": qty(m.block),
        })
    }

    fn receipt(&self, h: &Value) -> Value {
        let h = h.as_str().unwrap_or("").to_ascii_lowercase();
        match self.mined.get(&h) {
            Some(m) => json!({"transactionHash": h, "status": "0x1", "blockNumber": qty(m.block)}),
            None => Value::Null,
        }
    }

    fn block(&self, tag: &Value) -> Answer {
        let n = match tag.as_str() {
            Some("latest") | Some("pending") => self.head,
            Some(h) => u64::from_str_radix(h.trim_start_matches("0x"), 16)
                .map_err(|e| (-32602, e.to_string()))?,
            None => return Err((-32602, "no block".into())),
        };
        let time = self
            .times
            .get(&n)
            .copied()
            .unwrap_or(1_700_000_000 + n as i64 * 2);
        Ok(
            json!({"number": qty(n), "baseFeePerGas": qty(self.base_fee), "timestamp": qty(time as u64)}),
        )
    }

    fn get_logs(&mut self, f: &Value) -> Answer {
        self.get_logs_calls += 1;
        let num = |v: &Value| {
            u64::from_str_radix(v.as_str().unwrap_or("0x0").trim_start_matches("0x"), 16)
                .unwrap_or(0)
        };
        let (lo, hi) = (num(&f["fromBlock"]), num(&f["toBlock"]));
        if hi < lo {
            return Err((-32602, "invalid block range".into()));
        }
        if hi - lo + 1 > self.max_log_range {
            return Err((
                -32614,
                format!(
                    "eth_getLogs is limited to a {} block range",
                    self.max_log_range
                ),
            ));
        }
        let want = f["address"].as_str().unwrap_or("").to_ascii_lowercase();
        let topic = f["topics"][0].as_str().unwrap_or("").to_ascii_lowercase();
        Ok(Value::Array(
            self.logs
                .iter()
                .filter(|l| {
                    let b = num(&l["blockNumber"]);
                    (lo..=hi).contains(&b)
                        && l["address"].as_str().unwrap_or("").to_ascii_lowercase() == want
                        && l["topics"][0].as_str().unwrap_or("").to_ascii_lowercase() == topic
                })
                .cloned()
                .collect(),
        ))
    }

    fn call(&self, c: &Value) -> Answer {
        let to = c["to"].as_str().unwrap_or("").to_ascii_lowercase();
        let data = c["data"]
            .as_str()
            .or(c["input"].as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match self.calls.get(&(to, data)) {
            Some(r) => Ok(json!(r)),
            None => Err((3, "execution reverted".into())),
        }
    }

    fn code_of(&self, a: &Value) -> Value {
        let a = a.as_str().unwrap_or("").to_ascii_lowercase();
        json!(self.code.get(&a).cloned().unwrap_or_else(|| "0x".into()))
    }
}

pub type Shared = Arc<Mutex<Chain>>;

/// Starts the node; returns its URL and a handle to look inside it.
pub async fn serve(chain: Chain) -> (String, Shared) {
    let shared = Arc::new(Mutex::new(chain));
    let app = Router::new()
        .route("/", post(handle))
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, shared)
}

/// A node that answers everything with "request limit reached", as mainnet.base.org did; returns
/// its URL and how many requests reached it.
pub async fn serve_busy() -> (String, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route("/", post(busy))
        .with_state(hits.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, hits)
}

async fn busy(State(hits): State<Arc<AtomicUsize>>) -> (StatusCode, Json<Value>) {
    hits.fetch_add(1, Ordering::Relaxed);
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(
            json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32011, "message": "request limit reached"}}),
        ),
    )
}

async fn handle(State(c): State<Shared>, Json(req): Json<Value>) -> Json<Value> {
    let mut c = c.lock().unwrap();
    Json(match &req {
        Value::Array(reqs) => Value::Array(reqs.iter().map(|r| one(&mut c, r)).collect()),
        r => one(&mut c, r),
    })
}

type Answer = Result<Value, (i64, String)>;

fn one(c: &mut Chain, req: &Value) -> Value {
    let id = req["id"].clone();
    let p = &req["params"];
    let r: Answer = match req["method"].as_str().unwrap_or("") {
        "eth_chainId" => Ok(json!(qty(c.chain_id))),
        "eth_blockNumber" => Ok(json!(qty(c.head))),
        "eth_getTransactionCount" => {
            addr(&p[0]).map(|a| json!(qty(*c.nonces.get(&a).unwrap_or(&0))))
        }
        "eth_getBalance" => addr(&p[0]).map(|a| json!(qty(c.balance(a)))),
        "eth_maxPriorityFeePerGas" => Ok(json!(qty(c.tip))),
        "eth_getBlockByNumber" => c.block(&p[0]),
        "eth_estimateGas" => data_of(&p[0]["data"]).map(|d| json!(qty(intrinsic_gas(&d)))),
        "eth_sendRawTransaction" => c.accept(&p[0]),
        "eth_getTransactionReceipt" => Ok(c.receipt(&p[0])),
        "eth_getTransactionByHash" => Ok(c.tx(&p[0])),
        "eth_getLogs" => c.get_logs(&p[0]),
        "eth_call" => c.call(&p[0]),
        "eth_getCode" => Ok(c.code_of(&p[0])),
        m => Err((-32601, format!("the method {m} does not exist"))),
    };
    match r {
        Ok(v) => json!({"jsonrpc": "2.0", "id": id, "result": v}),
        Err((code, message)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
        }
    }
}

fn addr(v: &Value) -> Result<Address, (i64, String)> {
    Address::parse(v.as_str().unwrap_or("")).map_err(|e| (-32602, e.to_string()))
}

fn data_of(v: &Value) -> Result<Vec<u8>, (i64, String)> {
    unhex(v.as_str().unwrap_or("")).map_err(|e| (-32602, e.to_string()))
}
