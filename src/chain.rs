//! Putting a version, or another tool's hash, on the test network, and reading it back from chain
//! data alone.

use std::time::Duration;

use crate::anchor::{self, Chunk};
use crate::canon;
use crate::eth::{self, Address};
use crate::key::TestnetKey;
use crate::network::Network;
use crate::num;
use crate::rpc::Rpc;
use crate::store::Anchor;
use crate::tx::Eip1559;
use crate::{Context, Result, bail, time};

/// Below Base's per-transaction cap of 2^24 gas (EIP-7825).
const GAS_CAP: u64 = 16_000_000;

/// The node must be the network it claims to be, or nothing is signed or sent.
async fn check_chain(rpc: &Rpc, net: &Network) -> Result<()> {
    let id = rpc.chain_id().await?;
    if id != net.chain_id {
        bail!(
            "{} is chain {id}, not {} ({}): refusing to go on",
            rpc.url(),
            net.name,
            net.chain_id
        );
    }
    Ok(())
}

pub struct Job<'a> {
    pub hash: &'a str,
    pub canonical: &'a [u8],
    pub parent: Option<&'a str>,
    pub hash_only: bool,
}

/// Sends a version to `net` from the testnet key, to itself with zero value, and waits until
/// every transaction is mined. Returns what to record beside the version.
pub async fn publish(rpc: &Rpc, net: &Network, key: &TestnetKey, job: Job<'_>) -> Result<Anchor> {
    if canon::hash_hex(job.canonical) != job.hash {
        bail!("these bytes are not version {}", job.hash);
    }
    let version = eth::hash64(job.hash)?;
    let parent = job.parent.map(eth::hash64).transpose()?;
    let chunks = anchor::plan(version, parent, job.canonical, job.hash_only)?;
    let mode = if job.hash_only { "hash-only" } else { "full" };
    send(rpc, net, key, chunks, mode).await
}

/// Puts another tool's SHA-512 hash on `net`, and nothing else: one transaction holding the
/// calldata header alone (see [`Chunk::outside`]).
pub async fn anchor_outside(
    rpc: &Rpc,
    net: &Network,
    key: &TestnetKey,
    hash: [u8; 64],
) -> Result<Anchor> {
    send(rpc, net, key, vec![Chunk::outside(hash)], "outside").await
}

/// Signs every chunk with consecutive nonces, checks the key can pay for them all, sends them in
/// order and waits for each to be mined.
async fn send(
    rpc: &Rpc,
    net: &Network,
    key: &TestnetKey,
    mut chunks: Vec<Chunk>,
    mode: &str,
) -> Result<Anchor> {
    check_chain(rpc, net).await?;
    let from = key.address();
    let n = chunks.len();

    let nonce = rpc.nonce(from).await?;
    let tip = rpc.priority_fee().await?;
    let base = rpc.base_fee().await?;
    let max_fee = base.saturating_mul(2).saturating_add(tip);

    let mut signed = Vec::with_capacity(n);
    let mut earlier = Vec::new();
    for (i, chunk) in chunks.iter_mut().enumerate() {
        if i + 1 == n {
            chunk.earlier = earlier.clone();
        }
        let data = chunk.encode();
        let estimate = rpc.estimate_gas(from, from, &data).await?;
        let gas = estimate
            .max(anchor::intrinsic_gas(&data))
            .saturating_mul(11)
            / 10;
        if gas > GAS_CAP {
            bail!("chunk {i} needs {gas} gas, over the {GAS_CAP} a transaction may use");
        }
        let tx = Eip1559 {
            chain_id: net.chain_id,
            nonce: nonce + i as u64,
            max_priority_fee_per_gas: tip,
            max_fee_per_gas: max_fee,
            gas_limit: gas,
            to: Some(from),
            value: 0,
            data,
            access_list: Vec::new(),
        };
        let s = key.sign(&tx)?;
        earlier.push(s.hash());
        signed.push(s);
    }

    let need: u128 = signed
        .iter()
        .map(|s| u128::from(s.tx.gas_limit) * s.tx.max_fee_per_gas)
        .sum();
    let have = rpc.balance(from).await?;
    if have < need {
        bail!(
            "{from} holds {} ETH on {}, and sending this needs up to {} ETH: fund it from a \
             Base Sepolia faucet first",
            eth_amount(have),
            net.name,
            eth_amount(need)
        );
    }

    let mut txs = Vec::with_capacity(n);
    for (i, s) in signed.iter().enumerate() {
        let want = s.hash_hex();
        let got = rpc.send_raw(&s.raw()).await.context(|| {
            let sent = if txs.is_empty() {
                "none were sent".to_string()
            } else {
                format!("already sent: {}", txs.join(", "))
            };
            format!("sending transaction {} of {n} ({sent})", i + 1)
        })?;
        if got != want {
            bail!(
                "the node named transaction {} {got}, but it hashes to {want}",
                i + 1
            );
        }
        eprintln!("  sent {}/{n} {want}", i + 1);
        txs.push(want);
    }

    let mut block = 0;
    for h in txs.iter().rev() {
        let r = wait_for_receipt(rpc, h, Duration::from_secs(180)).await?;
        if !r.ok {
            bail!("{h} was mined but failed: {}", net.tx_url(h));
        }
        block = block.max(r.block);
    }
    Ok(Anchor {
        network: net.name.into(),
        chain_id: net.chain_id,
        mode: mode.into(),
        txs,
        from: from.checksum(),
        block: Some(block),
        recorded: time::now_rfc3339(),
    })
}

async fn wait_for_receipt(rpc: &Rpc, hash: &str, limit: Duration) -> Result<crate::rpc::Receipt> {
    let start = tokio::time::Instant::now();
    loop {
        if let Some(r) = rpc.receipt(hash).await? {
            return Ok(r);
        }
        if start.elapsed() > limit {
            bail!(
                "{hash} was sent but is not mined after {} s; run `mycylic verify` later",
                limit.as_secs()
            );
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

fn eth_amount(wei: u128) -> String {
    num::format_units(&wei.to_string(), 18, 8)
}

/// What the chain alone says a version is.
#[derive(Debug)]
pub struct Rebuilt {
    /// `0x`-hex for a Mycylic version; `sha512:` for another tool's hash.
    pub hash: String,
    pub parent: Option<String>,
    pub hash_only: bool,
    /// Another tool's hash, not a Mycylic version.
    pub outside: bool,
    /// The canonical bytes, hash checked; None for a hash-only anchor.
    pub bytes: Option<Vec<u8>>,
    pub from: Address,
    /// Every transaction in chunk order; the last is the head.
    pub txs: Vec<String>,
    pub block: Option<u64>,
}

/// Reads a version back from its head transaction: every chunk, from the same sender, in order,
/// and the joined bytes must hash to the version the chunks name.
pub async fn fetch(rpc: &Rpc, net: &Network, head: &str) -> Result<Rebuilt> {
    check_chain(rpc, net).await?;
    let head = head.to_ascii_lowercase();
    eth::hash32(&head).context(|| format!("{head:?} is not a transaction hash"))?;
    let tx = rpc
        .transaction(&head)
        .await?
        .context(|| format!("there is no transaction {head} on {}", net.name))?;
    let c = Chunk::decode(&tx.input).context(|| head.clone())?;
    if !c.is_head() {
        bail!(
            "{head} is chunk {} of {}; fetch the last one, which `mycylic log` shows",
            c.index + 1,
            c.count
        );
    }
    let mut txs: Vec<String> = c
        .earlier
        .iter()
        .map(|h| format!("0x{}", hex::encode(h)))
        .collect();
    let mut chunks = Vec::with_capacity(txs.len() + 1);
    for h in &txs {
        let t = rpc
            .transaction(h)
            .await?
            .context(|| format!("chunk {h} is missing from {}", net.name))?;
        if t.from != tx.from {
            bail!("chunk {h} came from {}, not {}", t.from, tx.from);
        }
        chunks.push(Chunk::decode(&t.input).context(|| h.clone())?);
    }
    let outside = c.is_outside();
    let hash = if outside {
        format!("sha512:{}", hex::encode(c.version))
    } else {
        format!("0x{}", hex::encode(c.version))
    };
    let parent = c.parent.map(|p| format!("0x{}", hex::encode(p)));
    let hash_only = c.hash_only();
    chunks.push(c);
    txs.push(head);
    let bytes = if hash_only {
        None
    } else {
        let bytes = anchor::reassemble(&chunks)?;
        let got = canon::hash_hex(&bytes);
        if got != hash {
            bail!("the chunks join into bytes that hash to {got}, not the {hash} they name");
        }
        let v = crate::graph::Version::from_canonical(&bytes)?;
        if v.parent != parent {
            bail!("the graph's parent and the calldata's parent differ");
        }
        Some(bytes)
    };
    Ok(Rebuilt {
        hash,
        parent,
        hash_only,
        outside,
        bytes,
        from: tx.from,
        txs,
        block: tx.block,
    })
}

/// Checks that a recorded anchor still carries this version, byte for byte, and that every one of
/// its transactions was mined and succeeded.
pub async fn verify(rpc: &Rpc, net: &Network, hash: &str, local: &[u8], a: &Anchor) -> Result<()> {
    let r = fetch(rpc, net, a.head()).await?;
    if r.hash != hash || r.outside {
        bail!("{} carries {}, not version {hash}", a.head(), r.hash);
    }
    if r.txs != a.txs {
        bail!("the chain lists other chunks than the ones recorded for {hash}");
    }
    if let Some(b) = &r.bytes
        && b.as_slice() != local
    {
        bail!("the graph on the chain differs from the one in this store");
    }
    mined_ok(rpc, net, &r.txs).await
}

/// Checks that a recorded outside anchor carries `name` (a `sha512:` name), and that its
/// transaction was mined and succeeded.
pub async fn verify_outside(rpc: &Rpc, net: &Network, name: &str, a: &Anchor) -> Result<()> {
    let r = fetch(rpc, net, a.head()).await?;
    if !r.outside || r.hash != name {
        bail!(
            "{} carries {}, not the outside hash {name}",
            a.head(),
            r.hash
        );
    }
    if r.txs != a.txs {
        bail!("the chain lists other transactions than the ones recorded for {name}");
    }
    mined_ok(rpc, net, &r.txs).await
}

async fn mined_ok(rpc: &Rpc, net: &Network, txs: &[String]) -> Result<()> {
    for h in txs {
        match rpc.receipt(h).await? {
            Some(rc) if rc.ok => {}
            Some(_) => bail!("{h} failed on {}", net.name),
            None => bail!("{h} is not mined yet"),
        }
    }
    Ok(())
}
