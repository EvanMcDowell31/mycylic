//! A small JSON-RPC client for Ethereum-style nodes: paced, patient with rate limits, and plain
//! about what it could not get.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::eth::{Address, unhex};
use crate::http::{self, Pace};
use crate::{Context, Result, bail};

/// A JSON-RPC client over one endpoint or an ordered list of them. With a list, it starts at the
/// first, moves on when one stays busy or can't be reached, and stays where it lands; and every
/// endpoint must report the expected chain id before it is used.
pub struct Rpc {
    urls: Vec<String>,
    paces: Vec<Pace>,
    client: reqwest::Client,
    current: AtomicUsize,
    /// Endpoints whose chain id is confirmed (all of them when none is expected).
    checked: Mutex<Vec<bool>>,
    /// Endpoints that answered at least one call.
    used: Mutex<Vec<bool>>,
    expect_chain: Option<u64>,
    retries: u32,
    next_id: AtomicU64,
}

/// A transaction as `eth_getTransactionByHash` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RpcTx {
    pub hash: String,
    pub from: Address,
    pub to: Option<Address>,
    pub input: Vec<u8>,
    pub nonce: u64,
    /// None while it waits to be mined.
    pub block: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub ok: bool,
    pub block: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Rpc {
    /// A client for `url`, keeping `gap` between requests unless the node is on this machine.
    pub fn new(url: &str, gap: Duration) -> Result<Rpc> {
        Rpc::build(&[url], gap, None)
    }

    /// Endpoints for one chain, tried in order; each must report `chain_id` before it is used.
    pub fn with_fallbacks(urls: &[&str], gap: Duration, chain_id: u64) -> Result<Rpc> {
        Rpc::build(urls, gap, Some(chain_id))
    }

    fn build(urls: &[&str], gap: Duration, expect_chain: Option<u64>) -> Result<Rpc> {
        if urls.is_empty() {
            bail!("no RPC endpoint given");
        }
        Ok(Rpc {
            urls: urls.iter().map(|u| u.to_string()).collect(),
            paces: urls.iter().map(|u| Pace::for_url(u, gap)).collect(),
            client: http::client()?,
            current: AtomicUsize::new(0),
            checked: Mutex::new(vec![expect_chain.is_none(); urls.len()]),
            used: Mutex::new(vec![false; urls.len()]),
            expect_chain,
            retries: 6,
            next_id: AtomicU64::new(1),
        })
    }

    /// How often a busy endpoint is asked again before giving up on it (six unless set).
    pub fn with_retries(mut self, retries: u32) -> Rpc {
        self.retries = retries;
        self
    }

    /// The endpoint in use.
    pub fn url(&self) -> &str {
        &self.urls[self.current.load(Ordering::Relaxed)]
    }

    /// The endpoints that answered at least one call, in the order given.
    pub fn used(&self) -> Vec<String> {
        let used = lock(&self.used);
        self.urls
            .iter()
            .zip(used.iter())
            .filter(|(_, u)| **u)
            .map(|(url, _)| url.clone())
            .collect()
    }

    async fn post(&self, body: &Value) -> Result<Value> {
        let n = self.urls.len();
        let start = self.current.load(Ordering::Relaxed);
        for k in 0..n {
            let i = (start + k) % n;
            let last = k + 1 == n;
            // With somewhere else to go, a busy endpoint gets three tries (about seven seconds).
            let retries = if last {
                self.retries
            } else {
                self.retries.min(3)
            };
            let answer = match self.ensure_chain(i, retries).await {
                Ok(()) => self.send_to(i, body, retries).await,
                Err(e) => Err(e),
            };
            match answer {
                Ok(v) => {
                    self.current.store(i, Ordering::Relaxed);
                    lock(&self.used)[i] = true;
                    return Ok(v);
                }
                Err(e) if !last => eprintln!(
                    "  {} didn't answer ({e}); trying {}",
                    http::host(&self.urls[i]),
                    http::host(&self.urls[(i + 1) % n])
                ),
                Err(e) => return Err(e),
            }
        }
        bail!("no RPC endpoint answered")
    }

    /// Asks an endpoint for its chain id once, when a chain is expected.
    async fn ensure_chain(&self, i: usize, retries: u32) -> Result<()> {
        let Some(want) = self.expect_chain else {
            return Ok(());
        };
        if lock(&self.checked)[i] {
            return Ok(());
        }
        let ask = json!({"jsonrpc": "2.0", "id": 0, "method": "eth_chainId", "params": []});
        let v = self.send_to(i, &ask, retries).await?;
        let id = qty_u64(&result_of("eth_chainId", &v)?, "eth_chainId")?;
        if id != want {
            bail!("{} is chain {id}, not {want}", http::host(&self.urls[i]));
        }
        lock(&self.checked)[i] = true;
        Ok(())
    }

    /// One request to one endpoint, asked again while it says it is busy.
    async fn send_to(&self, i: usize, body: &Value, retries: u32) -> Result<Value> {
        let url = &self.urls[i];
        let host = http::host(url);
        let mut attempt = 0;
        loop {
            self.paces[i].wait().await;
            let resp = self
                .client
                .post(url)
                .json(body)
                .send()
                .await
                .context(|| format!("asking {host}"))?;
            let status = resp.status();
            let asked = http::asked_wait(resp.headers());
            let busy = status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error();
            let text = resp
                .text()
                .await
                .context(|| format!("reading {host}'s answer"))?;
            let value: Option<Value> = serde_json::from_str(&text).ok();
            let limited = busy || value.as_ref().is_some_and(rate_limited);
            if limited {
                if attempt >= retries {
                    bail!(
                        "{host} still says it is busy after {} tries ({status}: {}). Its free limit is \
                         shared by everyone on this network address; try later, or pass --rpc with \
                         another endpoint",
                        attempt + 1,
                        text.trim().chars().take(120).collect::<String>()
                    );
                }
                let wait = http::patience(asked, attempt);
                eprintln!("  {host} is busy ({status}); waiting {} s", wait.as_secs());
                tokio::time::sleep(wait).await;
                attempt += 1;
                continue;
            }
            match value {
                Some(v) if status.is_success() => return Ok(v),
                _ => bail!(
                    "{host} answered {status}: {}",
                    text.trim().chars().take(200).collect::<String>()
                ),
            }
        }
    }

    /// One call; a JSON-RPC error comes back as an `Err` naming the method.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let v = self
            .post(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await?;
        result_of(method, &v)
    }

    /// Several calls in one request, each answered or failed on its own, in the order asked.
    pub async fn batch(&self, calls: &[(&str, Value)]) -> Result<Vec<Result<Value>>> {
        if calls.is_empty() {
            return Ok(Vec::new());
        }
        let first = self
            .next_id
            .fetch_add(calls.len() as u64, Ordering::Relaxed);
        let body: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(i, (m, p))| json!({"jsonrpc": "2.0", "id": first + i as u64, "method": m, "params": p}))
            .collect();
        let v = self.post(&Value::Array(body)).await?;
        let Value::Array(answers) = v else {
            // Some nodes answer a whole batch with one error object.
            let err = result_of(calls[0].0, &v).err();
            bail!(
                "{} does not take batches: {}",
                http::host(self.url()),
                err.map(|e| e.to_string()).unwrap_or_default()
            );
        };
        let mut out: Vec<Option<Result<Value>>> = (0..calls.len()).map(|_| None).collect();
        for a in &answers {
            if let Some(i) = a["id"].as_u64().and_then(|id| id.checked_sub(first))
                && let Some(slot) = out.get_mut(i as usize)
            {
                *slot = Some(result_of(calls[i as usize].0, a));
            }
        }
        Ok(out
            .into_iter()
            .enumerate()
            .map(|(i, r)| {
                r.unwrap_or_else(|| {
                    Err(crate::Error::new(format!(
                        "{}: no answer in the batch",
                        calls[i].0
                    )))
                })
            })
            .collect())
    }

    pub async fn chain_id(&self) -> Result<u64> {
        qty_u64(&self.call("eth_chainId", json!([])).await?, "eth_chainId")
    }

    pub async fn block_number(&self) -> Result<u64> {
        qty_u64(
            &self.call("eth_blockNumber", json!([])).await?,
            "eth_blockNumber",
        )
    }

    /// The next nonce, counting transactions still waiting to be mined.
    pub async fn nonce(&self, a: Address) -> Result<u64> {
        let v = self
            .call("eth_getTransactionCount", json!([a.lower(), "pending"]))
            .await?;
        qty_u64(&v, "eth_getTransactionCount")
    }

    /// In wei.
    pub async fn balance(&self, a: Address) -> Result<u128> {
        let v = self
            .call("eth_getBalance", json!([a.lower(), "latest"]))
            .await?;
        qty_u128(&v, "eth_getBalance")
    }

    pub async fn base_fee(&self) -> Result<u128> {
        let b = self
            .call("eth_getBlockByNumber", json!(["latest", false]))
            .await?;
        qty_u128(&b["baseFeePerGas"], "the latest block's baseFeePerGas")
    }

    pub async fn priority_fee(&self) -> Result<u128> {
        qty_u128(
            &self.call("eth_maxPriorityFeePerGas", json!([])).await?,
            "eth_maxPriorityFeePerGas",
        )
    }

    pub async fn estimate_gas(&self, from: Address, to: Address, data: &[u8]) -> Result<u64> {
        let v = self
            .call(
                "eth_estimateGas",
                json!([{"from": from.lower(), "to": to.lower(), "value": "0x0", "data": format!("0x{}", hex::encode(data))}]),
            )
            .await?;
        qty_u64(&v, "eth_estimateGas")
    }

    /// Sends signed bytes; returns the hash the node gives back.
    pub async fn send_raw(&self, raw: &[u8]) -> Result<String> {
        let v = self
            .call(
                "eth_sendRawTransaction",
                json!([format!("0x{}", hex::encode(raw))]),
            )
            .await?;
        match v.as_str() {
            Some(h) => Ok(h.to_ascii_lowercase()),
            None => bail!("eth_sendRawTransaction gave no hash"),
        }
    }

    pub async fn receipt(&self, hash: &str) -> Result<Option<Receipt>> {
        let v = self
            .call("eth_getTransactionReceipt", json!([hash]))
            .await?;
        if v.is_null() {
            return Ok(None);
        }
        Ok(Some(Receipt {
            ok: qty_u64(&v["status"], "a receipt's status")? == 1,
            block: qty_u64(&v["blockNumber"], "a receipt's blockNumber")?,
        }))
    }

    pub async fn transaction(&self, hash: &str) -> Result<Option<RpcTx>> {
        let v = self.call("eth_getTransactionByHash", json!([hash])).await?;
        if v.is_null() {
            return Ok(None);
        }
        let addr = |x: &Value, what: &str| -> Result<Address> {
            Address::parse(
                x.as_str()
                    .context(|| format!("the transaction has no {what}"))?,
            )
        };
        Ok(Some(RpcTx {
            hash: v["hash"].as_str().unwrap_or(hash).to_ascii_lowercase(),
            from: addr(&v["from"], "from")?,
            to: match &v["to"] {
                Value::Null => None,
                x => Some(addr(x, "to")?),
            },
            input: unhex(
                v["input"]
                    .as_str()
                    .context(|| "the transaction has no input")?,
            )?,
            nonce: qty_u64(&v["nonce"], "a transaction's nonce")?,
            block: match &v["blockNumber"] {
                Value::Null => None,
                x => Some(qty_u64(x, "a transaction's blockNumber")?),
            },
        }))
    }
}

fn result_of(method: &str, v: &Value) -> Result<Value> {
    if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
        bail!(
            "{method}: {} (code {})",
            e["message"].as_str().unwrap_or("error"),
            e["code"]
        );
    }
    match v.get("result") {
        Some(r) => Ok(r.clone()),
        None => bail!("{method}: the answer has no result"),
    }
}

/// A JSON-RPC answer saying "slow down", as public endpoints send with HTTP 200 or 429.
fn rate_limited(v: &Value) -> bool {
    let one = |e: &Value| {
        let code = e["code"].as_i64();
        let msg = e["message"].as_str().unwrap_or("").to_ascii_lowercase();
        matches!(code, Some(-32011) | Some(-32029))
            || msg.contains("request limit reached")
            || msg.contains("rate limit")
            || msg.contains("too many requests")
    };
    match v {
        Value::Array(items) => items.iter().any(|x| one(&x["error"])),
        _ => one(&v["error"]),
    }
}

/// A `0x` hex quantity.
pub fn qty_u128(v: &Value, what: &str) -> Result<u128> {
    let s = v.as_str().context(|| format!("{what} is missing"))?;
    let h = s
        .strip_prefix("0x")
        .context(|| format!("{what} {s:?} is not 0x-hex"))?;
    if h.is_empty() {
        bail!("{what} {s:?} is empty");
    }
    u128::from_str_radix(h, 16).context(|| format!("{what} {s:?} is not a number that fits"))
}

pub fn qty_u64(v: &Value, what: &str) -> Result<u64> {
    let n = qty_u128(v, what)?;
    u64::try_from(n).context(|| format!("{what} is too large"))
}

pub fn qty(n: impl Into<u128>) -> String {
    format!("{:#x}", n.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_quantities_and_errors() {
        assert_eq!(qty_u64(&json!("0x2105"), "x").unwrap(), 8453);
        assert!(qty_u64(&json!("2105"), "x").is_err());
        assert!(qty_u64(&json!("0x"), "x").is_err());
        assert_eq!(qty(255u64), "0xff");
        assert_eq!(qty(0u64), "0x0");
        assert!(rate_limited(
            &json!({"error": {"code": -32011, "message": "request limit reached"}})
        ));
        assert!(!rate_limited(
            &json!({"error": {"code": -32000, "message": "nonce too low"}})
        ));
        assert!(rate_limited(
            &json!([{"result": "0x1"}, {"error": {"code": 429, "message": "Too Many Requests"}}])
        ));
        let err = result_of(
            "eth_x",
            &json!({"error": {"code": -32000, "message": "nonce too low"}}),
        );
        assert_eq!(
            err.unwrap_err().to_string(),
            "eth_x: nonce too low (code -32000)"
        );
    }
}
