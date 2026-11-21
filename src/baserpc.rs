//! Token data on Base from public JSON-RPC endpoints. base.blockscout.com refuses plain clients
//! with a bot check, and Mycylic won't disguise itself to pass one, so it reads the chain instead:
//! Transfer logs walked back from the newest block in small, adaptive ranges, then balances and
//! contract code for the addresses those logs name.
//!
//! The RPC can't rank a token's holders, so here they are the largest balances among the
//! addresses seen in the fetched transfers (`source.holders.basis` is `"seen"`), and labels are
//! short hashes: the chain publishes no names a plain RPC call can read.

use std::collections::{BTreeSet, HashMap};

use serde_json::{Value, json};

use crate::eth::{Address, unhex};
use crate::graph::{Account, Chain, Holder, HoldersBasis, TokenData, TokenInfo, Transfer};
use crate::rpc::{Rpc, qty, qty_u64};
use crate::{Context, Result, bail, num};

/// Free public endpoints, no key, in the order tried. Both served `eth_getLogs` to `mycylic/0.1`
/// on 21 Nov 2026; Base's own `mainnet.base.org` refused it from this Mac ("request limit
/// reached"), and base.drpc.org returned fewer logs than these for the same blocks.
pub const BASE_RPCS: &[&str] = &["https://base-rpc.publicnode.com", "https://1rpc.io/base"];
pub const BASE_CHAIN_ID: u64 = 8453;
/// keccak-256 of `Transfer(address,address,uint256)`.
pub const TRANSFER_TOPIC: &str =
    "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";

const FIRST_SPAN: u64 = 200;
const MAX_SPAN: u64 = 5_000;
/// Thirty days of two-second blocks.
const LOOKBACK: u64 = 30 * 24 * 1_800;
const MAX_LOG_CALLS: usize = 150;
const BATCH: usize = 10;
const MAX_CODE_CHECKS: usize = 2_000;

struct Log {
    block: u64,
    index: u64,
    tx: String,
    from: Address,
    to: Address,
    value: String,
    time: Option<i64>,
}

pub async fn fetch(
    rpc: &Rpc,
    token: Address,
    holders: usize,
    transfers: usize,
) -> Result<TokenData> {
    let id = rpc.chain_id().await?;
    if id != BASE_CHAIN_ID {
        bail!("{} is chain {id}, not Base ({BASE_CHAIN_ID})", rpc.url());
    }
    let info = token_info(rpc, token).await?;
    eprintln!(
        "{} ({}) on base, from {} (the explorer's API refuses plain clients)",
        info.symbol,
        info.name,
        crate::http::host(rpc.url())
    );
    let head = rpc.block_number().await?;
    let mut logs = transfer_logs(rpc, token, head, transfers).await?;
    fill_times(rpc, &mut logs).await?;
    logs.retain(|l| l.time.is_some());

    // Who appears most, busiest first; the zero address (mints and burns) holds nothing.
    let mut activity: HashMap<Address, usize> = HashMap::new();
    for l in &logs {
        *activity.entry(l.from).or_default() += 1;
        *activity.entry(l.to).or_default() += 1;
    }
    let mut busiest: Vec<(Address, usize)> = activity.into_iter().collect();
    busiest.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let candidates: Vec<Address> = busiest
        .iter()
        .map(|(a, _)| *a)
        .filter(|a| !a.is_zero())
        .take((holders * 3).clamp(holders, 300))
        .collect();
    let mut held = balances(rpc, token, &candidates).await?;
    held.sort_by(|a, b| num::cmp(&b.1, &a.1).then(a.0.cmp(&b.0)));
    held.truncate(holders);
    eprintln!(
        "  holders: {} (largest balances among those addresses)",
        held.len()
    );

    let mut checked: Vec<Address> = held.iter().map(|(a, _)| *a).collect();
    for (a, _) in &busiest {
        if checked.len() >= MAX_CODE_CHECKS {
            break;
        }
        if !checked.contains(a) {
            checked.push(*a);
        }
    }
    let code = code_kinds(rpc, &checked).await?;
    eprintln!("  contract code checked for {} addresses", checked.len());
    let account = |a: Address| {
        let (contract, tags) = match code.get(&a) {
            Some(Code::Contract) => (true, vec![]),
            Some(Code::Delegated) => (false, vec!["eip-7702".to_string()]),
            _ => (false, vec![]),
        };
        Account {
            address: Some(a),
            contract,
            label: None,
            tags,
        }
    };
    Ok(TokenData {
        token: info,
        holders: held
            .into_iter()
            .map(|(a, balance)| Holder {
                account: account(a),
                balance,
            })
            .collect(),
        holders_basis: HoldersBasis::Seen,
        transfers: logs
            .into_iter()
            .map(|l| Transfer {
                from: account(l.from),
                to: account(l.to),
                value: l.value,
                time: l.time.unwrap_or(0),
                block: l.block,
                log_index: l.index,
                tx: l.tx,
            })
            .collect(),
        api: rpc.used().join(", "),
    })
}

/// Several calls, ten to a batch, one at a time where the node takes no batches.
async fn calls(rpc: &Rpc, reqs: &[(&'static str, Value)]) -> Result<Vec<Result<Value>>> {
    let mut out = Vec::with_capacity(reqs.len());
    for group in reqs.chunks(BATCH) {
        match rpc.batch(group).await {
            Ok(r) => out.extend(r),
            Err(e) if e.to_string().contains("does not take batches") => {
                for (m, p) in group {
                    out.push(rpc.call(m, p.clone()).await);
                }
            }
            Err(e) => return Err(e),
        }
    }
    Ok(out)
}

fn eth_call(to: Address, data: String) -> (&'static str, Value) {
    (
        "eth_call",
        json!([{"to": to.lower(), "data": data}, "latest"]),
    )
}

fn returned(r: &Result<Value>) -> Option<Vec<u8>> {
    r.as_ref().ok()?.as_str().and_then(|h| unhex(h).ok())
}

async fn token_info(rpc: &Rpc, token: Address) -> Result<TokenInfo> {
    // name(), symbol(), decimals(), totalSupply()
    let reqs: Vec<_> = ["0x06fdde03", "0x95d89b41", "0x313ce567", "0x18160ddd"]
        .iter()
        .map(|s| eth_call(token, s.to_string()))
        .collect();
    let r = calls(rpc, &reqs).await?;
    let decimals = returned(&r[2])
        .and_then(|b| abi_uint(&b))
        .and_then(|d| d.parse::<u32>().ok())
        .filter(|d| *d <= 255);
    let supply = returned(&r[3]).and_then(|b| abi_uint(&b));
    let (Some(decimals), Some(supply)) = (decimals, supply) else {
        bail!(
            "{token} doesn't answer as an ERC-20 token on Base: decimals() and totalSupply() gave nothing"
        );
    };
    Ok(TokenInfo {
        chain: Chain::Base,
        address: token,
        name: returned(&r[0])
            .and_then(|b| abi_string(&b))
            .unwrap_or_default(),
        symbol: returned(&r[1])
            .and_then(|b| abi_string(&b))
            .unwrap_or_default(),
        decimals,
        supply,
        holders_total: None,
    })
}

/// A node refuses a range with too many logs in many ways; all of them mean "ask for less".
fn too_wide(msg: &str) -> bool {
    let m = msg.to_ascii_lowercase();
    [
        "range",
        "too many",
        "more than",
        "limit exceeded",
        "too large",
        "response size",
        "exceed",
        "timeout",
    ]
    .iter()
    .any(|k| m.contains(k))
        && !m.contains("request limit reached")
}

async fn transfer_logs(rpc: &Rpc, token: Address, head: u64, want: usize) -> Result<Vec<Log>> {
    let floor = head.saturating_sub(LOOKBACK);
    let (mut hi, mut span, mut asked) = (head, FIRST_SPAN, 0);
    let (mut out, mut nft) = (Vec::new(), 0usize);
    while out.len() < want && hi >= floor && asked < MAX_LOG_CALLS {
        let lo = hi.saturating_sub(span - 1).max(floor);
        asked += 1;
        let filter = json!([{
            "address": token.lower(),
            "topics": [TRANSFER_TOPIC],
            "fromBlock": qty(lo),
            "toBlock": qty(hi),
        }]);
        match rpc.call("eth_getLogs", filter).await {
            Ok(Value::Array(logs)) => {
                let before = out.len();
                for l in &logs {
                    match parse_log(l)? {
                        Parsed::Erc20(x) => out.push(x),
                        Parsed::Nft => nft += 1,
                        Parsed::Skip => {}
                    }
                }
                eprintln!("  transfers: {} (blocks {lo} to {hi})", out.len());
                // Fewer than were still wanted: look further back in one go next time.
                if out.len() - before < want.saturating_sub(before) {
                    span = (span * 2).min(MAX_SPAN);
                }
                if lo == 0 || lo == floor {
                    break;
                }
                hi = lo - 1;
            }
            Ok(_) => bail!("eth_getLogs answered with something other than a list"),
            Err(e) if span > 1 && too_wide(&e.to_string()) => span = (span / 2).max(1),
            Err(e) => return Err(e),
        }
    }
    if out.is_empty() && nft > 0 {
        bail!(
            "{token} looks like an NFT collection (ERC-721); Mycylic graphs ERC-20 tokens for now"
        );
    }
    out.sort_by_key(|l| std::cmp::Reverse((l.block, l.index)));
    out.truncate(want);
    Ok(out)
}

enum Parsed {
    Erc20(Log),
    Nft,
    Skip,
}

fn parse_log(l: &Value) -> Result<Parsed> {
    if l["removed"].as_bool() == Some(true) {
        return Ok(Parsed::Skip);
    }
    let topics = l["topics"].as_array().context(|| "a log without topics")?;
    if topics.len() == 4 {
        return Ok(Parsed::Nft);
    }
    let data = unhex(l["data"].as_str().unwrap_or("0x"))?;
    if topics.len() != 3 || data.len() != 32 {
        return Ok(Parsed::Skip);
    }
    let value =
        num::hex_to_dec(&format!("0x{}", hex::encode(&data))).context(|| "a log's value")?;
    let time = match &l["blockTimestamp"] {
        Value::Null => None,
        t => Some(qty_u64(t, "a log's blockTimestamp")? as i64),
    };
    Ok(Parsed::Erc20(Log {
        block: qty_u64(&l["blockNumber"], "a log's blockNumber")?,
        index: qty_u64(&l["logIndex"], "a log's logIndex")?,
        tx: l["transactionHash"]
            .as_str()
            .unwrap_or("")
            .to_ascii_lowercase(),
        from: topic_address(&topics[1])?,
        to: topic_address(&topics[2])?,
        value,
        time,
    }))
}

fn topic_address(t: &Value) -> Result<Address> {
    let b = unhex(t.as_str().context(|| "a topic that is not a string")?)?;
    if b.len() != 32 || b[..12] != [0; 12] {
        bail!("a Transfer topic that is not an address");
    }
    let mut a = [0u8; 20];
    a.copy_from_slice(&b[12..]);
    Ok(Address(a))
}

/// Logs from older nodes carry no `blockTimestamp`. Base makes a block at a fixed interval, so
/// three blocks that agree on it give every time between them; otherwise each block is asked.
async fn fill_times(rpc: &Rpc, logs: &mut [Log]) -> Result<()> {
    let blocks: BTreeSet<u64> = logs
        .iter()
        .filter(|l| l.time.is_none())
        .map(|l| l.block)
        .collect();
    let (Some(&lo), Some(&hi)) = (blocks.first(), blocks.last()) else {
        return Ok(());
    };
    let mid = lo + (hi - lo) / 2;
    let refs = block_times(rpc, &[lo, mid, hi]).await?;
    let t = |b: u64| refs.get(&b).copied();
    let times: HashMap<u64, i64> = match (t(lo), t(mid), t(hi)) {
        (Some(a), Some(m), Some(z)) if hi > lo && (z - a) % (hi - lo) as i64 == 0 => {
            let step = (z - a) / (hi - lo) as i64;
            if m == a + step * (mid - lo) as i64 {
                blocks
                    .iter()
                    .map(|&b| (b, a + step * (b - lo) as i64))
                    .collect()
            } else {
                block_times(rpc, &blocks.iter().copied().collect::<Vec<_>>()).await?
            }
        }
        (Some(a), _, _) if hi == lo => HashMap::from([(lo, a)]),
        _ => block_times(rpc, &blocks.iter().copied().collect::<Vec<_>>()).await?,
    };
    for l in logs.iter_mut().filter(|l| l.time.is_none()) {
        l.time = times.get(&l.block).copied();
    }
    Ok(())
}

async fn block_times(rpc: &Rpc, blocks: &[u64]) -> Result<HashMap<u64, i64>> {
    let reqs: Vec<_> = blocks
        .iter()
        .map(|&b| ("eth_getBlockByNumber", json!([qty(b), false])))
        .collect();
    let r = calls(rpc, &reqs).await?;
    let mut out = HashMap::new();
    for (b, v) in blocks.iter().zip(r) {
        if let Ok(v) = v
            && let Ok(t) = qty_u64(&v["timestamp"], "a block's timestamp")
        {
            out.insert(*b, t as i64);
        }
    }
    Ok(out)
}

async fn balances(rpc: &Rpc, token: Address, who: &[Address]) -> Result<Vec<(Address, String)>> {
    let reqs: Vec<_> = who
        .iter()
        .map(|a| eth_call(token, format!("0x70a08231{:0>64}", hex::encode(a.0))))
        .collect();
    let r = calls(rpc, &reqs).await?;
    Ok(who
        .iter()
        .zip(r)
        .filter_map(|(a, v)| {
            let b = abi_uint(&returned(&v)?)?;
            (b != "0").then_some((*a, b))
        })
        .collect())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Code {
    None,
    Contract,
    /// An account delegated to code under EIP-7702: `0xef0100` and an address. Still a person's.
    Delegated,
}

async fn code_kinds(rpc: &Rpc, who: &[Address]) -> Result<HashMap<Address, Code>> {
    let reqs: Vec<_> = who
        .iter()
        .map(|a| ("eth_getCode", json!([a.lower(), "latest"])))
        .collect();
    let r = calls(rpc, &reqs).await?;
    Ok(who
        .iter()
        .zip(r)
        .map(|(a, v)| {
            let code = returned(&v).unwrap_or_default();
            let kind = match code.as_slice() {
                [] => Code::None,
                [0xef, 0x01, 0x00, rest @ ..] if rest.len() == 20 => Code::Delegated,
                _ => Code::Contract,
            };
            (*a, kind)
        })
        .collect())
}

/// A uint256 return value as a decimal.
fn abi_uint(b: &[u8]) -> Option<String> {
    if b.len() < 32 {
        return None;
    }
    num::hex_to_dec(&format!("0x{}", hex::encode(&b[..32])))
}

/// A string return value, or the bytes32 some early tokens return instead.
fn abi_string(b: &[u8]) -> Option<String> {
    let clean = |s: &[u8]| {
        let t: String = String::from_utf8_lossy(s)
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        t.trim().to_string()
    };
    if b.len() == 32 {
        let end = b.iter().position(|&x| x == 0).unwrap_or(32);
        return Some(clean(&b[..end]));
    }
    let word = |at: usize| -> Option<usize> {
        let w = b.get(at..at + 32)?;
        if w[..24].iter().any(|&x| x != 0) {
            return None;
        }
        usize::try_from(u64::from_be_bytes(w[24..].try_into().ok()?)).ok()
    };
    let off = word(0)?;
    let len = word(off)?;
    Some(clean(
        b.get(off + 32..off.checked_add(32)?.checked_add(len)?)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_abi_returns() {
        let mut s = vec![0u8; 31];
        s.push(0x20);
        s.extend([0u8; 31]);
        s.push(4);
        s.extend(b"USDC");
        s.extend([0u8; 28]);
        assert_eq!(abi_string(&s).as_deref(), Some("USDC"));
        let mut mkr = b"MKR".to_vec();
        mkr.resize(32, 0);
        assert_eq!(abi_string(&mkr).as_deref(), Some("MKR"));
        assert_eq!(abi_string(&[1, 2]), None);
        let mut six = [0u8; 32];
        six[31] = 6;
        assert_eq!(abi_uint(&six).as_deref(), Some("6"));
    }

    #[test]
    fn knows_a_range_that_is_too_wide() {
        assert!(too_wide(
            "eth_getLogs: query returned more than 10000 results (code -32005)"
        ));
        assert!(too_wide(
            "eth_getLogs: block range is too large (code -32614)"
        ));
        assert!(!too_wide(
            "eth_getLogs: request limit reached (code -32011)"
        ));
    }
}
