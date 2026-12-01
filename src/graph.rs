//! The graph format, version 2: what a version holds, and how its bytes and its hash are made.
//!
//! A version is canonical JSON (see [`crate::canon`]) with nodes sorted by `id` and edges by
//! `(from, to, kind, relation, label)`, then by their metadata. Its name is SHA-512 of those bytes
//! (CNSA 2.0). Anything learned after hashing, such as the transaction that carries it or the ref that
//! points at it, lives beside it in the store.
//!
//! Three kinds of graph use it so far:
//! - **A token** ([`token_graph`]): accounts and contracts as nodes, transfers as edges.
//! - **A history of versions kept elsewhere**, such as Irie's zen ([`crate::zen`]): each state the
//!   thing has been in is a node, and each step from one state to the next is an edge.
//! - **A graph read from a file**, such as a JSON Graph ([`crate::jgf`]): its nodes are items and its
//!   edges are links, each keeping what the file says about it.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::eth::Address;
use crate::{Result, bail, canon, num, time};

/// Version 2 names versions by SHA-512; version 1 (keccak-256) was never published.
pub const FORMAT: &str = "mycylic/2";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Version {
    pub format: String,
    /// The version this one follows, as `0x`-hex, or null for the first.
    pub parent: Option<String>,
    /// When it was made, RFC 3339 in UTC to the second.
    pub created: String,
    /// Where the graph came from. For a token: see [`token_graph`].
    pub source: Value,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Address,
    Contract,
    Token,
    /// One state of a history kept elsewhere: its id is the `sha512:` digest of its `settings`.
    State,
    /// A node of a graph read from a file: its own kind, if it has one, is in its `metadata`.
    Item,
}

/// A version in a history kept elsewhere, as that history names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// Its `sha512:` name.
    pub name: String,
    /// When it was made, RFC 3339 in UTC to the second.
    pub created: String,
    /// What changed, in the history's own words.
    pub why: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    /// Chain-prefixed and lower case: `eth:0x1f98…`.
    pub id: String,
    pub kind: Kind,
    /// The ENS name or explorer tag, else a short hash.
    pub label: String,
    /// Base units held, as a decimal string; only for nodes whose balance was fetched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance: Option<String>,
    /// Basis points of supply; present with `balance` when the supply is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share: Option<u32>,
    /// Explorer tags, sorted.
    #[serde(default)]
    pub tags: Vec<String>,
    /// For a state: the versions that had it, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<Entry>,
    /// For a state: seconds it was kept before a later version replaced it. The newest version's
    /// time is still running, so it is left out (the source says since when).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<u64>,
    /// For a state: the settings it stands for, whose canonical bytes hash to its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Value>,
    /// For an item: everything the file says about it, as it says it (an object).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

/// Kept in alphabetical order, so sorting by the enum sorts by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeKind {
    /// A tie in a graph read from a file, such as `made-by`: see `relation`.
    Link,
    /// From one state to the next: the versions that made that change.
    Step,
    Transfer,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub kind: EdgeKind,
    /// How many transfers or steps this edge stands for; a link has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    /// For transfers: the sum moved, in base units, as a decimal string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<String>,
    /// The first and last of those transfers or steps, RFC 3339 in UTC; a link has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// For steps: the versions that took it, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Entry>,
    /// For a link: what the file calls the tie, such as `made-by`, if it names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relation: Option<String>,
    /// For a link: its label, if the file gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// For a link: everything the file says about it, as it says it (an object).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

impl Version {
    /// The canonical bytes: what is hashed, stored and put on-chain.
    pub fn canonical(&self) -> Result<Vec<u8>> {
        let mut v = self.clone();
        for n in &mut v.nodes {
            n.tags.sort();
            n.tags.dedup();
        }
        v.nodes.sort_by(|a, b| a.id.cmp(&b.id));
        // Links in a file can share their ends, relation and label, so their metadata decides.
        let meta = |e: &Edge| {
            e.metadata
                .as_ref()
                .map(|m| canon::to_vec(m).unwrap_or_default())
        };
        v.edges.sort_by(|a, b| {
            (&a.from, &a.to, a.kind, &a.relation, &a.label)
                .cmp(&(&b.from, &b.to, b.kind, &b.relation, &b.label))
                .then_with(|| meta(a).cmp(&meta(b)))
        });
        canon::to_vec(&v)
    }

    /// SHA-512 of the canonical bytes, as `0x`-hex.
    pub fn hash(&self) -> Result<String> {
        Ok(canon::hash_hex(&self.canonical()?))
    }

    /// Reads a version back from its bytes, refusing any that are not exactly canonical or not
    /// a well-formed graph.
    pub fn from_canonical(bytes: &[u8]) -> Result<Version> {
        let v: Version = serde_json::from_slice(bytes)?;
        v.check()?;
        if v.canonical()? != bytes {
            bail!("these bytes hold a graph, but not in canonical form");
        }
        Ok(v)
    }

    /// The rules every version keeps.
    pub fn check(&self) -> Result<()> {
        if self.format != FORMAT {
            bail!(
                "unknown graph format {:?} (this Mycylic reads {FORMAT})",
                self.format
            );
        }
        if let Some(p) = &self.parent
            && !is_hash(p)
        {
            bail!("parent {p:?} is not a 0x-hex hash");
        }
        if time::normalize(&self.created).as_deref() != Some(self.created.as_str()) {
            bail!(
                "created {:?} is not RFC 3339 in UTC to the second",
                self.created
            );
        }
        let mut ids = BTreeSet::new();
        for n in &self.nodes {
            if n.id.is_empty() {
                bail!("a node has an empty id");
            }
            if !ids.insert(n.id.as_str()) {
                bail!("node {} appears twice", n.id);
            }
            if let Some(b) = &n.balance
                && !num::is_canonical(b)
            {
                bail!(
                    "node {} has balance {b:?}, not a decimal of base units",
                    n.id
                );
            }
            if n.share.is_some_and(|s| s > 10_000) {
                bail!("node {} has a share over 10000 basis points", n.id);
            }
            if n.kind == Kind::State {
                let Some(settings) = n.settings.as_ref().filter(|s| s.is_object()) else {
                    bail!("state {} has no settings", n.id);
                };
                if canon::digest(&canon::to_vec(settings)?) != n.id {
                    bail!("state {} is not the digest of its settings", n.id);
                }
                if n.versions.is_empty() {
                    bail!("state {} lists no versions", n.id);
                }
            }
            if n.kind == Kind::Item {
                let plain = n.balance.is_none()
                    && n.share.is_none()
                    && n.versions.is_empty()
                    && n.kept.is_none()
                    && n.settings.is_none();
                if !plain {
                    bail!(
                        "item {} has a balance, share or settings, which only accounts and states have",
                        n.id
                    );
                }
                if n.metadata.as_ref().is_some_and(|m| !m.is_object()) {
                    bail!("item {} has metadata that isn't an object", n.id);
                }
            } else if n.metadata.is_some() {
                bail!("node {} has metadata, which only items have", n.id);
            }
            check_entries(&n.id, &n.versions)?;
        }
        for e in &self.edges {
            if !ids.contains(e.from.as_str()) || !ids.contains(e.to.as_str()) {
                bail!("edge {} → {} names a node that isn't there", e.from, e.to);
            }
            if e.kind == EdgeKind::Link {
                let plain = e.count.is_none()
                    && e.total.is_none()
                    && e.first.is_none()
                    && e.last.is_none()
                    && e.steps.is_empty();
                if !plain {
                    bail!(
                        "link {} → {} has a count, total, time or steps, which only transfers and steps have",
                        e.from,
                        e.to
                    );
                }
                if e.metadata.as_ref().is_some_and(|m| !m.is_object()) {
                    bail!(
                        "link {} → {} has metadata that isn't an object",
                        e.from,
                        e.to
                    );
                }
                continue;
            }
            if e.relation.is_some() || e.label.is_some() || e.metadata.is_some() {
                bail!(
                    "edge {} → {} has a relation, label or metadata, which only links have",
                    e.from,
                    e.to
                );
            }
            let ok = e.count.is_some_and(|c| c > 0)
                && match e.kind {
                    EdgeKind::Transfer => {
                        e.steps.is_empty() && e.total.as_deref().is_some_and(num::is_canonical)
                    }
                    EdgeKind::Step => e.total.is_none() && e.count == Some(e.steps.len() as u64),
                    EdgeKind::Link => false,
                };
            if !ok {
                bail!("edge {} → {} has a bad count, total or steps", e.from, e.to);
            }
            check_entries(&format!("edge {} → {}", e.from, e.to), &e.steps)?;
            for t in [&e.first, &e.last] {
                let Some(t) = t else {
                    bail!("edge {} → {} has no first or last time", e.from, e.to);
                };
                if time::normalize(t).as_deref() != Some(t.as_str()) {
                    bail!(
                        "edge {} → {} has time {t:?}, not RFC 3339 in UTC",
                        e.from,
                        e.to
                    );
                }
            }
        }
        Ok(())
    }
}

/// Each entry is named by a `sha512:` digest and dated RFC 3339 in UTC, to the second.
fn check_entries(owner: &str, entries: &[Entry]) -> Result<()> {
    for x in entries {
        if !canon::is_digest(&x.name) {
            bail!("{owner} lists {:?}, not a sha512: name", x.name);
        }
        if time::normalize(&x.created).as_deref() != Some(x.created.as_str()) {
            bail!(
                "{owner} lists {} at {:?}, not RFC 3339 in UTC",
                x.name,
                x.created
            );
        }
    }
    Ok(())
}

/// `0x` and 128 lower-case hex digits: a SHA-512 version name.
pub fn is_hash(s: &str) -> bool {
    s.len() == 130
        && s.starts_with("0x")
        && s[2..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// ---------- token graphs ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chain {
    Eth,
    Base,
}

impl Chain {
    pub fn parse(s: &str) -> Result<Chain> {
        match s {
            "eth" | "ethereum" => Ok(Chain::Eth),
            "base" => Ok(Chain::Base),
            _ => bail!("unknown chain {s:?}: use eth or base"),
        }
    }

    /// The prefix of node ids on this chain.
    pub fn prefix(self) -> &'static str {
        match self {
            Chain::Eth => "eth",
            Chain::Base => "base",
        }
    }
}

/// What the chain says about the token itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenInfo {
    pub chain: Chain,
    pub address: Address,
    pub name: String,
    pub symbol: String,
    pub decimals: u32,
    /// Total supply in base units, as a canonical decimal.
    pub supply: String,
    /// How many holders the explorer counts, when it says.
    pub holders_total: Option<u64>,
}

/// One account as a source describes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub address: Option<Address>,
    pub contract: bool,
    /// The ENS name or explorer tag, if there is one.
    pub label: Option<String>,
    pub tags: Vec<String>,
}

impl Account {
    pub fn at(address: Address) -> Account {
        Account {
            address: Some(address),
            ..Account::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub account: Account,
    /// Base units held, as a canonical decimal.
    pub balance: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub from: Account,
    pub to: Account,
    /// Base units moved, as a canonical decimal.
    pub value: String,
    /// Seconds since the Unix epoch.
    pub time: i64,
    pub block: u64,
    pub log_index: u64,
    pub tx: String,
}

/// How the holders were chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldersBasis {
    /// The token's largest holders, as the explorer ranks them.
    Top,
    /// The largest balances among the addresses seen in the fetched transfers.
    Seen,
}

/// Everything fetched for one token graph.
#[derive(Clone, Debug)]
pub struct TokenData {
    pub token: TokenInfo,
    pub holders: Vec<Holder>,
    pub holders_basis: HoldersBasis,
    /// Newest first or in any order; repeats of one log are counted once.
    pub transfers: Vec<Transfer>,
    /// The API the data came from.
    pub api: String,
}

/// Builds a token's holder and transfer graph: one node per account, one `transfer` edge per
/// (from, to) pair, summing what moved. Transfers of zero are left out (they move nothing, and
/// are the usual tool of address poisoning) and counted in `source.transfers.zero`.
pub fn token_graph(d: &TokenData, parent: Option<String>, created: String) -> Result<Version> {
    let t = &d.token;
    let prefix = t.chain.prefix();
    let id = |a: &Address| format!("{prefix}:{}", a.lower());

    let mut accounts: BTreeMap<Address, Account> = BTreeMap::new();
    let mut merge = |a: &Account| -> Result<Address> {
        let Some(addr) = a.address else {
            bail!("an account came with no address");
        };
        let e = accounts.entry(addr).or_insert_with(|| Account::at(addr));
        e.contract |= a.contract;
        if e.label.is_none() {
            e.label = a.label.clone().filter(|l| !l.trim().is_empty());
        }
        e.tags.extend(a.tags.iter().cloned());
        Ok(addr)
    };

    let mut balances: BTreeMap<Address, &str> = BTreeMap::new();
    for h in &d.holders {
        let a = merge(&h.account)?;
        if !num::is_canonical(&h.balance) {
            bail!("holder {a} has balance {:?}, not a decimal", h.balance);
        }
        balances.insert(a, &h.balance);
    }

    struct Acc {
        count: u64,
        total: String,
        first: i64,
        last: i64,
    }
    let mut edges: BTreeMap<(Address, Address), Acc> = BTreeMap::new();
    let mut logs = BTreeSet::new();
    let (mut kept, mut zero) = (0u64, 0u64);
    let mut blocks: Option<(u64, u64)> = None;
    for tr in &d.transfers {
        if !logs.insert((tr.tx.as_str(), tr.log_index)) {
            continue;
        }
        if !num::is_canonical(&tr.value) {
            bail!("transfer {} has value {:?}, not a decimal", tr.tx, tr.value);
        }
        blocks = Some(match blocks {
            None => (tr.block, tr.block),
            Some((lo, hi)) => (lo.min(tr.block), hi.max(tr.block)),
        });
        if tr.value == "0" {
            zero += 1;
            continue;
        }
        let (from, to) = (merge(&tr.from)?, merge(&tr.to)?);
        kept += 1;
        let e = edges.entry((from, to)).or_insert(Acc {
            count: 0,
            total: "0".into(),
            first: tr.time,
            last: tr.time,
        });
        e.count += 1;
        e.total = num::add(&e.total, &tr.value);
        e.first = e.first.min(tr.time);
        e.last = e.last.max(tr.time);
    }
    merge(&Account::at(t.address))?;

    let nodes = accounts
        .values()
        .map(|a| {
            let addr = a.address.unwrap_or(t.address);
            let is_token = addr == t.address;
            let label = if is_token {
                [&t.symbol, &t.name]
                    .into_iter()
                    .find(|s| !s.trim().is_empty())
                    .cloned()
                    .unwrap_or_else(|| addr.short())
            } else {
                a.label.clone().unwrap_or_else(|| addr.short())
            };
            let balance = balances.get(&addr).map(|b| b.to_string());
            let share = balance.as_deref().and_then(|b| num::bps(b, &t.supply));
            let mut tags = a.tags.clone();
            tags.sort();
            tags.dedup();
            Node {
                id: id(&addr),
                kind: if is_token {
                    Kind::Token
                } else if a.contract {
                    Kind::Contract
                } else {
                    Kind::Address
                },
                label,
                balance,
                share,
                tags,
                versions: Vec::new(),
                kept: None,
                settings: None,
                metadata: None,
            }
        })
        .collect();

    let edges = edges
        .into_iter()
        .map(|((from, to), e)| Edge {
            from: id(&from),
            to: id(&to),
            kind: EdgeKind::Transfer,
            count: Some(e.count),
            total: Some(e.total),
            first: Some(time::rfc3339(e.first)),
            last: Some(time::rfc3339(e.last)),
            steps: Vec::new(),
            relation: None,
            label: None,
            metadata: None,
        })
        .collect();

    let mut holders = json!({
        "basis": match d.holders_basis { HoldersBasis::Top => "top", HoldersBasis::Seen => "seen" },
        "count": d.holders.len(),
    });
    if let Some(total) = t.holders_total {
        holders["total"] = json!(total);
    }
    let mut transfers = json!({ "count": kept, "zero": zero });
    if let Some((lo, hi)) = blocks {
        transfers["first_block"] = json!(lo);
        transfers["last_block"] = json!(hi);
    }
    let source = json!({
        "kind": "token",
        "chain": prefix,
        "api": d.api,
        "token": {
            "address": id(&t.address),
            "name": t.name,
            "symbol": t.symbol,
            "decimals": t.decimals,
            "supply": t.supply,
        },
        "holders": holders,
        "transfers": transfers,
    });

    let v = Version {
        format: FORMAT.into(),
        parent,
        created,
        source,
        nodes,
        edges,
    };
    v.check()?;
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(n: u8) -> Address {
        Address([n; 20])
    }

    fn sample() -> TokenData {
        let named = |n: u8, label: &str, contract: bool, tags: &[&str]| Account {
            address: Some(addr(n)),
            contract,
            label: Some(label.into()),
            tags: tags.iter().map(|s| s.to_string()).collect(),
        };
        let tr = |from: Account, to: Account, value: &str, time: i64, i: u64| Transfer {
            from,
            to,
            value: value.into(),
            time,
            block: 100 + i,
            log_index: i,
            tx: format!("0x{i:064x}"),
        };
        TokenData {
            token: TokenInfo {
                chain: Chain::Eth,
                address: addr(0xaa),
                name: "Test Token".into(),
                symbol: "TT".into(),
                decimals: 18,
                supply: "1000".into(),
                holders_total: Some(3),
            },
            holders: vec![
                Holder {
                    account: named(1, "Exchange 1", false, &["exchange"]),
                    balance: "600".into(),
                },
                Holder {
                    account: Account::at(addr(2)),
                    balance: "300".into(),
                },
            ],
            holders_basis: HoldersBasis::Top,
            transfers: vec![
                tr(
                    Account::at(addr(1)),
                    Account::at(addr(2)),
                    "5",
                    1_700_000_100,
                    3,
                ),
                tr(
                    Account::at(addr(1)),
                    Account::at(addr(2)),
                    "7",
                    1_700_000_000,
                    2,
                ),
                tr(
                    named(3, "pool", true, &["dex"]),
                    Account::at(addr(1)),
                    "1",
                    1_700_000_050,
                    1,
                ),
                tr(
                    Account::at(addr(9)),
                    Account::at(addr(1)),
                    "0",
                    1_700_000_060,
                    0,
                ),
            ],
            api: "https://example.test/api/v2".into(),
        }
    }

    #[test]
    fn builds_nodes_and_summed_edges() {
        let v = token_graph(&sample(), None, "2026-11-21T00:00:00Z".into()).unwrap();
        let ids: Vec<&str> = v.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "eth:0x0101010101010101010101010101010101010101",
                "eth:0x0202020202020202020202020202020202020202",
                "eth:0x0303030303030303030303030303030303030303",
                "eth:0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            ],
            "the zero-value sender is left out; the token is always there"
        );
        let n1 = &v.nodes[0];
        assert_eq!(
            (n1.label.as_str(), n1.balance.as_deref(), n1.share, n1.kind),
            ("Exchange 1", Some("600"), Some(6000), Kind::Address)
        );
        assert_eq!(v.nodes[1].label, "0x0202…0202");
        assert_eq!(v.nodes[2].kind, Kind::Contract);
        assert_eq!(
            (v.nodes[3].kind, v.nodes[3].label.as_str()),
            (Kind::Token, "TT")
        );
        let e = &v.edges[0];
        assert_eq!(
            (
                e.count,
                e.total.as_deref(),
                e.first.as_deref(),
                e.last.as_deref()
            ),
            (
                Some(2),
                Some("12"),
                Some("2023-11-14T22:13:20Z"),
                Some("2023-11-14T22:15:00Z")
            )
        );
        assert_eq!(
            v.source["transfers"],
            json!({"count": 3, "zero": 1, "first_block": 100, "last_block": 103})
        );
        assert_eq!(
            v.source["holders"],
            json!({"basis": "top", "count": 2, "total": 3})
        );
    }

    #[test]
    fn same_input_same_hash_in_any_order() {
        let a = sample();
        let mut b = sample();
        b.holders.reverse();
        b.transfers.reverse();
        b.transfers.push(b.transfers[0].clone()); // a page fetched twice
        let created = "2026-11-21T00:00:00Z".to_string();
        let va = token_graph(&a, None, created.clone()).unwrap();
        let vb = token_graph(&b, None, created).unwrap();
        assert_eq!(va.canonical().unwrap(), vb.canonical().unwrap());
        assert_eq!(va.hash().unwrap(), vb.hash().unwrap());
        // Pinned, so a change to the format can't slip by unnoticed.
        assert_eq!(
            va.hash().unwrap(),
            "0x36c0f671ab485fe2a48bf8fe98f0efcd75e10768b95a9d87977c8d13d861fc445d380d1ea634cfef8a50e9e619b4237bbeaed3f19984c9bebe3db1b51ddbe56f"
        );
    }

    #[test]
    fn canonical_bytes_are_exact() {
        let v = Version {
            format: FORMAT.into(),
            parent: None,
            created: "2026-11-21T00:00:00Z".into(),
            source: json!({"z": 1, "a": "x"}),
            nodes: vec![
                Node {
                    id: "eth:0x02".into(),
                    kind: Kind::Contract,
                    label: "b".into(),
                    balance: None,
                    share: None,
                    tags: vec!["y".into(), "x".into(), "y".into()],
                    versions: vec![],
                    kept: None,
                    settings: None,
                    metadata: None,
                },
                Node {
                    id: "eth:0x01".into(),
                    kind: Kind::Address,
                    label: "a".into(),
                    balance: Some("5".into()),
                    share: Some(1),
                    tags: vec![],
                    versions: vec![],
                    kept: None,
                    settings: None,
                    metadata: None,
                },
            ],
            edges: vec![Edge {
                from: "eth:0x01".into(),
                to: "eth:0x02".into(),
                kind: EdgeKind::Transfer,
                count: Some(1),
                total: Some("5".into()),
                first: Some("2026-11-21T00:00:00Z".into()),
                last: Some("2026-11-21T00:00:00Z".into()),
                steps: vec![],
                relation: None,
                label: None,
                metadata: None,
            }],
        };
        let bytes = v.canonical().unwrap();
        assert_eq!(
            String::from_utf8(bytes.clone()).unwrap(),
            concat!(
                r#"{"created":"2026-11-21T00:00:00Z","#,
                r#""edges":[{"count":1,"first":"2026-11-21T00:00:00Z","from":"eth:0x01","kind":"transfer","last":"2026-11-21T00:00:00Z","to":"eth:0x02","total":"5"}],"#,
                r#""format":"mycylic/2","#,
                r#""nodes":[{"balance":"5","id":"eth:0x01","kind":"address","label":"a","share":1,"tags":[]},"#,
                r#"{"id":"eth:0x02","kind":"contract","label":"b","tags":["x","y"]}],"#,
                r#""parent":null,"source":{"a":"x","z":1}}"#
            )
        );
        let back = Version::from_canonical(&bytes).unwrap();
        assert_eq!(back.canonical().unwrap(), bytes);
    }

    #[test]
    fn refuses_bytes_that_are_not_canonical() {
        let v = token_graph(&sample(), None, "2026-11-21T00:00:00Z".into()).unwrap();
        let pretty = serde_json::to_vec_pretty(&v).unwrap();
        assert!(Version::from_canonical(&pretty).is_err());
        let good = v.canonical().unwrap();
        assert!(Version::from_canonical(&good).is_ok());
        let mut other = v.clone();
        other.format = "mycylic/9".into();
        assert!(Version::from_canonical(&canon::to_vec(&other).unwrap()).is_err());
    }

    #[test]
    fn checks_its_rules() {
        let mut v = token_graph(&sample(), None, "2026-11-21T00:00:00Z".into()).unwrap();
        v.edges[0].to = "eth:0xnothere".into();
        assert!(v.check().is_err());
        let mut v = token_graph(&sample(), None, "2026-11-21T00:00:00.5Z".into());
        assert!(v.is_err());
        v = token_graph(
            &sample(),
            Some("0x12".into()),
            "2026-11-21T00:00:00Z".into(),
        );
        assert!(v.is_err());
    }
}
