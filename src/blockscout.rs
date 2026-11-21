//! Token data on Ethereum from Blockscout's API v2, which answers plain clients with no key.
//!
//! Labels are what the explorer publishes, and nothing more: an ENS name, else its highest-ranked
//! name tag, else a verified contract's name. Tags are its generic and protocol tag slugs.

use std::time::Duration;

use reqwest::StatusCode;
use serde_json::Value;

use crate::eth::Address;
use crate::graph::{Account, Chain, Holder, HoldersBasis, TokenData, TokenInfo, Transfer};
use crate::http::{self, Pace};
use crate::{Context, Result, bail, num, time};

pub const ETH: &str = "https://eth.blockscout.com/api/v2";

pub struct Blockscout {
    pub base: String,
    client: reqwest::Client,
    pace: Pace,
    retries: u32,
}

impl Blockscout {
    pub fn new(base: &str) -> Result<Blockscout> {
        Ok(Blockscout {
            base: base.trim_end_matches('/').to_string(),
            client: http::client()?,
            pace: Pace::for_url(base, Duration::from_millis(300)),
            retries: 6,
        })
    }

    async fn get(&self, path: &str, query: &[(String, String)]) -> Result<Value> {
        let host = http::host(&self.base).to_string();
        let mut url = reqwest::Url::parse(&format!("{}{path}", self.base))
            .context(|| format!("{}{path} is not a URL", self.base))?;
        if !query.is_empty() {
            let mut q = url.query_pairs_mut();
            for (k, v) in query {
                q.append_pair(k, v);
            }
        }
        let mut attempt = 0;
        loop {
            self.pace.wait().await;
            let resp = self
                .client
                .get(url.clone())
                .header("accept", "application/json")
                .send()
                .await
                .context(|| format!("asking {host}"))?;
            let status = resp.status();
            if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
                if attempt >= self.retries {
                    bail!(
                        "{host} still answers {status} after {} tries; try again later",
                        attempt + 1
                    );
                }
                let wait =
                    http::asked_wait(resp.headers()).unwrap_or_else(|| http::backoff(attempt));
                eprintln!("  {host} is busy ({status}); waiting {} s", wait.as_secs());
                tokio::time::sleep(wait).await;
                attempt += 1;
                continue;
            }
            let text = resp
                .text()
                .await
                .context(|| format!("reading {host}'s answer"))?;
            if text.trim_start().starts_with('<') {
                bail!(
                    "{host} answered {status} with a web page, not data: likely a bot check. Mycylic \
                     won't disguise itself to pass one; use the chain's RPC, or an API key"
                );
            }
            if status == StatusCode::NOT_FOUND {
                bail!("{host} knows no such token ({path})");
            }
            if !status.is_success() {
                bail!(
                    "{host} answered {status}: {}",
                    text.chars().take(200).collect::<String>()
                );
            }
            return serde_json::from_str(&text).context(|| format!("{host}'s answer is not JSON"));
        }
    }

    pub async fn token(&self, chain: Chain, a: Address) -> Result<TokenInfo> {
        let t = self.get(&format!("/tokens/{}", a.checksum()), &[]).await?;
        let kind = t["type"].as_str().unwrap_or("unknown");
        if kind != "ERC-20" {
            bail!("{a} is a {kind} token; Mycylic graphs ERC-20 tokens for now");
        }
        let decimals = text_of(&t["decimals"]).and_then(|d| d.parse::<u32>().ok());
        Ok(TokenInfo {
            chain,
            address: a,
            name: t["name"].as_str().unwrap_or("").trim().to_string(),
            symbol: t["symbol"].as_str().unwrap_or("").trim().to_string(),
            decimals: decimals.unwrap_or(0),
            supply: text_of(&t["total_supply"])
                .and_then(|s| num::canonical(&s))
                .unwrap_or_else(|| "0".into()),
            holders_total: text_of(&t["holders_count"]).and_then(|h| h.parse().ok()),
        })
    }

    /// The token's largest holders, as Blockscout ranks them, 50 to a page.
    pub async fn holders(&self, a: Address, limit: usize) -> Result<Vec<Holder>> {
        let path = format!("/tokens/{}/holders", a.checksum());
        let mut out = Vec::new();
        let mut query = Vec::new();
        while out.len() < limit {
            let page = self.get(&path, &query).await?;
            let items = page["items"]
                .as_array()
                .context(|| "Blockscout sent holders without items")?;
            for it in items {
                if out.len() >= limit {
                    break;
                }
                let Some(balance) = text_of(&it["value"]).and_then(|v| num::canonical(&v)) else {
                    continue;
                };
                out.push(Holder {
                    account: account(&it["address"])?,
                    balance,
                });
            }
            eprintln!("  holders: {}", out.len());
            match next_page(&page["next_page_params"]) {
                Some(q) if !items.is_empty() => query = q,
                _ => break,
            }
        }
        Ok(out)
    }

    /// The token's latest transfers, newest first, 50 to a page.
    pub async fn transfers(&self, a: Address, limit: usize) -> Result<Vec<Transfer>> {
        let path = format!("/tokens/{}/transfers", a.checksum());
        let mut out = Vec::new();
        let mut query = Vec::new();
        while out.len() < limit {
            let page = self.get(&path, &query).await?;
            let items = page["items"]
                .as_array()
                .context(|| "Blockscout sent transfers without items")?;
            for it in items {
                if out.len() >= limit {
                    break;
                }
                if let Some(t) = transfer(it)? {
                    out.push(t);
                }
            }
            eprintln!("  transfers: {}", out.len());
            match next_page(&page["next_page_params"]) {
                Some(q) if !items.is_empty() => query = q,
                _ => break,
            }
        }
        Ok(out)
    }

    pub async fn fetch(
        &self,
        chain: Chain,
        a: Address,
        holders: usize,
        transfers: usize,
    ) -> Result<TokenData> {
        let token = self.token(chain, a).await?;
        eprintln!(
            "{} ({}) on {}, from {}",
            token.symbol,
            token.name,
            chain.prefix(),
            http::host(&self.base)
        );
        let holders = self.holders(a, holders).await?;
        let transfers = self.transfers(a, transfers).await?;
        Ok(TokenData {
            token,
            holders,
            holders_basis: HoldersBasis::Top,
            transfers,
            api: self.base.clone(),
        })
    }
}

/// A string, or a number written as one (Blockscout sends both).
fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn next_page(v: &Value) -> Option<Vec<(String, String)>> {
    let m = v.as_object()?;
    Some(
        m.iter()
            .filter_map(|(k, v)| text_of(v).map(|t| (k.clone(), t)))
            .collect(),
    )
}

/// An account as Blockscout describes one: `{hash, is_contract, ens_domain_name, name, metadata}`.
pub fn account(v: &Value) -> Result<Account> {
    let hash = v["hash"]
        .as_str()
        .context(|| "Blockscout sent an account without a hash")?;
    let address = Address::parse(hash)?;
    let nonempty = |s: Option<&str>| s.map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let tags = v["metadata"]["tags"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    // The highest-ranked name tag; the first of equals, as the explorer lists them.
    let mut best: Option<(i64, String)> = None;
    for t in tags.iter().filter(|t| t["tagType"] == "name") {
        let ord = t["ordinal"].as_i64().unwrap_or(0);
        if let Some(n) = nonempty(t["name"].as_str())
            && best.as_ref().is_none_or(|(o, _)| ord > *o)
        {
            best = Some((ord, n));
        }
    }
    let contract = v["is_contract"].as_bool().unwrap_or(false);
    let label = nonempty(v["ens_domain_name"].as_str())
        .or(best.map(|(_, n)| n))
        .or_else(|| {
            if contract {
                nonempty(v["name"].as_str())
            } else {
                None
            }
        });
    let mut slugs: Vec<String> = tags
        .iter()
        .filter(|t| t["tagType"] == "generic" || t["tagType"] == "protocol")
        .filter_map(|t| nonempty(t["slug"].as_str()))
        .collect();
    if v["is_scam"].as_bool() == Some(true) {
        slugs.push("scam".into());
    }
    Ok(Account {
        address: Some(address),
        contract,
        label,
        tags: slugs,
    })
}

/// One transfer item, or None when it lacks an amount or a time (a pending one, say).
pub fn transfer(it: &Value) -> Result<Option<Transfer>> {
    let Some(value) = text_of(&it["total"]["value"]).and_then(|v| num::canonical(&v)) else {
        return Ok(None);
    };
    let Some(time) = it["timestamp"].as_str().and_then(time::parse_rfc3339) else {
        return Ok(None);
    };
    let block = it["block_number"]
        .as_u64()
        .or_else(|| text_of(&it["block_number"])?.parse().ok());
    let Some(block) = block else {
        return Ok(None);
    };
    Ok(Some(Transfer {
        from: account(&it["from"])?,
        to: account(&it["to"])?,
        value,
        time,
        block,
        log_index: it["log_index"].as_u64().unwrap_or(0),
        tx: it["transaction_hash"]
            .as_str()
            .unwrap_or("")
            .to_ascii_lowercase(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn labels_come_from_what_the_explorer_publishes() {
        let binance = json!({
            "hash": "0x5a52E96BAcdaBb82fd05763E25335261B270Efcb", "is_contract": false, "name": null,
            "ens_domain_name": null, "is_scam": false,
            "metadata": {"tags": [
                {"tagType": "name", "name": "Binance: Hot Wallet", "ordinal": 10, "slug": "binance-hot-wallet"},
                {"tagType": "generic", "name": "Exchange", "ordinal": 0, "slug": "exchange"},
                {"tagType": "name", "name": "Binance 28", "ordinal": 0, "slug": "binance-28"},
                {"tagType": "protocol", "name": "Binance", "ordinal": 0, "slug": "binance"},
                {"tagType": "note", "name": "note_0", "ordinal": 0, "slug": "note0"}
            ]}
        });
        let a = account(&binance).unwrap();
        assert_eq!(a.label.as_deref(), Some("Binance: Hot Wallet"));
        assert_eq!(a.tags, ["exchange", "binance"]);
        assert!(!a.contract);

        let ens = json!({"hash": "0x5a52e96bacdabb82fd05763e25335261b270efcb", "ens_domain_name": "vitalik.eth", "metadata": binance["metadata"]});
        assert_eq!(account(&ens).unwrap().label.as_deref(), Some("vitalik.eth"));

        let pool = json!({"hash": "0xb86F8e45E12bFf145FA4e23fA173A1f09dcd1351", "is_contract": true, "name": "MetricOmmPool", "metadata": null, "is_scam": true});
        let p = account(&pool).unwrap();
        assert_eq!(
            (p.label.as_deref(), p.contract, p.tags.clone()),
            (Some("MetricOmmPool"), true, vec!["scam".to_string()])
        );

        let eoa_with_name = json!({"hash": "0x5a52e96bacdabb82fd05763e25335261b270efcb", "is_contract": false, "name": "someone"});
        assert_eq!(
            account(&eoa_with_name).unwrap().label,
            None,
            "only contracts take their source name"
        );
    }

    #[test]
    fn reads_a_transfer_item() {
        let it = json!({
            "block_number": 26463030, "log_index": 61, "timestamp": "2026-11-21T10:57:59.000000Z",
            "transaction_hash": "0xA396189E72E57AAA9A1B36A30330A772584AC226BA94D8D1BB0314D65057CE20",
            "from": {"hash": "0x99bA8Aa6B4727AcCb11f7C35CfE3F4042C1c3546", "is_contract": true},
            "to": {"hash": "0xb86F8e45E12bFf145FA4e23fA173A1f09dcd1351", "is_contract": true},
            "total": {"decimals": "18", "value": "18759106350633700650"}
        });
        let t = transfer(&it).unwrap().unwrap();
        assert_eq!(
            (t.block, t.log_index, t.value.as_str()),
            (26463030, 61, "18759106350633700650")
        );
        assert_eq!(time::rfc3339(t.time), "2026-11-21T10:57:59Z");
        assert!(t.tx.starts_with("0xa396"));
        let pending =
            json!({"from": it["from"], "to": it["to"], "total": it["total"], "timestamp": null});
        assert!(transfer(&pending).unwrap().is_none());
    }
}
