//! `mycylic token` on both chains, against the fake explorer and the fake node.

use serde_json::json;

use mycylic::baserpc::TRANSFER_TOPIC;
use mycylic::eth::Address;
use mycylic::graph::Kind;
use mycylic::rpc::qty;

use crate::common::{Dirs, address, run};
use crate::fake_blockscout::{self, Explorer, account};
use crate::fake_rpc::{self, Chain};

fn hex_addr(i: u64) -> String {
    address(i).checksum()
}

fn explorer(transfers: usize, holders: usize) -> Explorer {
    let token = hex_addr(9_999);
    let who = |i: u64| match i {
        0 => account(
            &hex_addr(0),
            false,
            None,
            Some("Big Exchange: Hot Wallet"),
            true,
        ),
        1 => account(&hex_addr(1), false, Some("someone.eth"), None, false),
        2 => account(&hex_addr(2), true, None, None, false),
        _ => account(&hex_addr(i), i.is_multiple_of(3), None, None, false),
    };
    Explorer {
        address: token.clone(),
        token: json!({
            "address_hash": token, "name": "Synthetic", "symbol": "SYN", "decimals": "18",
            "total_supply": "10000000000000000000", "holders_count": "4321", "type": "ERC-20",
        }),
        holders: (0..holders as u64)
            .map(|i| json!({"address": who(i), "value": ((holders as u64 - i) * 10u64.pow(15)).to_string(), "token_id": null}))
            .collect(),
        transfers: (0..transfers as u64)
            .map(|k| {
                let block = 26_000_000 - k / 3;
                json!({
                    "block_number": block, "log_index": k % 3,
                    "timestamp": mycylic::time::rfc3339(1_763_700_000 - (k / 3) as i64 * 12),
                    "transaction_hash": format!("0x{k:064x}"),
                    "from": who(k % 17), "to": who((k * 5 + 1) % 23),
                    "total": {"decimals": "18", "value": if k % 10 == 9 { "0".to_string() } else { (k + 1).to_string() + "000" }},
                    "type": "token_transfer",
                })
            })
            .collect(),
        agents: Vec::new(),
        pages: 0,
    }
}

#[tokio::test]
async fn graphs_a_token_on_ethereum() {
    let (api, ex) = fake_blockscout::serve(explorer(120, 60)).await;
    let token = ex.lock().unwrap().address.clone();
    let d = Dirs::new("token-eth");
    let out = run(
        &d,
        &[
            "token",
            "eth",
            &token,
            "--api",
            &api,
            "--transfers",
            "120",
            "--holders",
            "60",
        ],
    )
    .await
    .unwrap();
    assert!(
        out.contains("SYN on eth, 60 holders, 108 transfers"),
        "{out}"
    );
    assert_eq!(
        ex.lock().unwrap().pages,
        2 + 3,
        "two pages of holders, three of transfers"
    );
    assert!(
        ex.lock().unwrap().agents.iter().all(|a| a == "mycylic/0.1"),
        "Mycylic names itself plainly"
    );

    let s = d.store();
    let (hash, name) = s.resolve(None).unwrap();
    assert_eq!(name.as_deref(), Some("eth-syn"));
    let v = s.get(&hash).unwrap();
    assert_eq!(
        v.source["transfers"]["zero"], 12,
        "zero-value transfers counted, not drawn"
    );
    assert_eq!(
        v.source["holders"],
        json!({"basis": "top", "count": 60, "total": 4321})
    );
    let node = |i: u64| {
        let id = format!("eth:{}", address(i).lower());
        v.nodes.iter().find(|n| n.id == id).unwrap().clone()
    };
    assert_eq!(node(0).label, "Big Exchange: Hot Wallet");
    assert_eq!(node(0).tags, ["exchange"]);
    assert_eq!(node(1).label, "someone.eth");
    assert_eq!(
        (node(2).kind, node(2).label.as_str()),
        (Kind::Contract, "SomePool")
    );
    assert_eq!(node(0).share, Some(60), "6e16 of 1e19 is 0.6%");
    assert_eq!(node(4).label, address(4).short());
    let tok = v.nodes.iter().find(|n| n.kind == Kind::Token).unwrap();
    assert_eq!(tok.label, "SYN");

    // A second run follows the first.
    run(
        &d,
        &["token", "eth", &token, "--api", &api, "--transfers", "30"],
    )
    .await
    .unwrap();
    let (second, _) = s.resolve(None).unwrap();
    assert_eq!(
        s.get(&second).unwrap().parent.as_deref(),
        Some(hash.as_str())
    );
    let log = run(&d, &["log"]).await.unwrap();
    assert_eq!(log.matches("version 0x").count(), 2, "{log}");
}

#[tokio::test]
async fn says_plainly_what_it_cannot_graph() {
    let mut ex = explorer(5, 5);
    ex.token["type"] = json!("ERC-721");
    let (api, ex) = fake_blockscout::serve(ex).await;
    let token = ex.lock().unwrap().address.clone();
    let d = Dirs::new("token-nft");
    let err = run(&d, &["token", "eth", &token, "--api", &api])
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("ERC-721 token; Mycylic graphs ERC-20"),
        "{err}"
    );
    let err = run(&d, &["token", "eth", &hex_addr(1), "--api", &api])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("knows no such token"), "{err}");
    let err = run(&d, &["token", "sol", &token])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("unknown chain"), "{err}");
    let bad = token.to_lowercase().replacen('a', "A", 1);
    if bad[2..] != token[2..] && bad.chars().any(|c| c.is_ascii_uppercase()) {
        let err = run(&d, &["token", "eth", &bad, "--api", &api])
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("checksum"), "{err}");
    }
}

fn word(hex: &str) -> String {
    format!("{:0>64}", hex)
}

fn abi_string(s: &str) -> String {
    let mut out = word("20") + &word(&format!("{:x}", s.len()));
    let mut data = hex::encode(s);
    while !data.len().is_multiple_of(64) {
        data.push('0');
    }
    out.push_str(&data);
    format!("0x{out}")
}

/// A Base node holding one ERC-20 token, its Transfer logs, balances and contract code.
fn base_fixture() -> (Address, Chain) {
    let token = address(7_777);
    let t = token.lower();
    let mut c = Chain::new(8453);
    c.head = 1_000;
    c.max_log_range = 30; // the node refuses wide ranges, as public ones do
    let call = |c: &mut Chain, data: &str, ret: String| {
        c.calls.insert((t.clone(), data.to_string()), ret);
    };
    call(&mut c, "0x06fdde03", abi_string("Base Coin"));
    call(&mut c, "0x95d89b41", abi_string("BCN"));
    call(&mut c, "0x313ce567", format!("0x{}", word("6")));
    call(
        &mut c,
        "0x18160ddd",
        format!("0x{}", word(&format!("{:x}", 1_000_000_000_000u64))),
    );
    for i in 0..12u64 {
        let bal = format!("0x{}", word(&format!("{:x}", (i + 1) * 1_000_000)));
        call(
            &mut c,
            &format!("0x70a08231{}", word(&hex::encode(address(i).0))),
            bal,
        );
    }
    let topic = |a: Address| format!("0x{}", word(&hex::encode(a.0)));
    for k in 0..60u64 {
        let block = 1_000 - k * 2;
        let (from, to) = (address(k % 9), address((k * 5 + 1) % 12));
        c.logs.push(json!({
            "address": t, "blockNumber": qty(block), "logIndex": qty(k % 2),
            "transactionHash": format!("0x{:064x}", k + 1), "removed": false,
            "topics": [TRANSFER_TOPIC, topic(from), topic(to)],
            "data": format!("0x{}", word(&format!("{:x}", k + 1))),
        }));
    }
    c.code.insert(address(3).lower(), "0x6080604052".into());
    c.code.insert(
        address(5).lower(),
        format!("0xef0100{}", hex::encode([0x22u8; 20])),
    );
    (token, c)
}

#[tokio::test]
async fn graphs_a_token_on_base_from_the_rpc() {
    let (token, c) = base_fixture();
    let (url, chain) = fake_rpc::serve(c).await;

    let d = Dirs::new("token-base");
    let out = run(
        &d,
        &[
            "token",
            "base",
            &token.checksum(),
            "--rpc",
            &url,
            "--transfers",
            "50",
            "--holders",
            "5",
        ],
    )
    .await
    .unwrap();
    assert!(
        out.contains("BCN on base, 5 holders, 50 transfers"),
        "{out}"
    );
    assert!(
        chain.lock().unwrap().get_logs_calls > 2,
        "the range shrank to fit the node"
    );
    let s = d.store();
    let (hash, name) = s.resolve(None).unwrap();
    assert_eq!(name.as_deref(), Some("base-bcn"));
    let v = s.get(&hash).unwrap();
    assert_eq!(v.source["holders"], json!({"basis": "seen", "count": 5}));
    assert_eq!(v.source["token"]["decimals"], 6);
    let node = |i: u64| {
        let id = format!("base:{}", address(i).lower());
        v.nodes.iter().find(|n| n.id == id).cloned()
    };
    assert_eq!(node(3).unwrap().kind, Kind::Contract);
    let delegated = node(5).unwrap();
    assert_eq!(
        (delegated.kind, delegated.tags.clone()),
        (Kind::Address, vec!["eip-7702".to_string()])
    );
    assert_eq!(
        node(11).unwrap().balance.as_deref(),
        Some("12000000"),
        "the largest balance seen"
    );
    assert!(node(6).unwrap().balance.is_none(), "not among the top five");
    // No log carried a time, so they came from the blocks: 1_700_000_000 + 2 s a block.
    let e = &v.edges[0];
    let t = mycylic::time::parse_rfc3339(e.first.as_deref().unwrap()).unwrap();
    assert_eq!((t - 1_700_000_000) % 2, 0);
    assert!(v.edges.iter().all(|e| e.first <= e.last));
}

#[tokio::test]
async fn an_nft_on_base_is_named_as_one() {
    let token = address(8_888);
    let mut c = Chain::new(8453);
    let t = token.lower();
    c.calls
        .insert((t.clone(), "0x313ce567".into()), format!("0x{}", word("0")));
    c.calls
        .insert((t.clone(), "0x18160ddd".into()), format!("0x{}", word("a")));
    c.logs.push(json!({
        "address": t, "blockNumber": qty(990u64), "logIndex": "0x0", "transactionHash": format!("0x{:064x}", 1),
        "topics": [TRANSFER_TOPIC, format!("0x{}", word("1")), format!("0x{}", word("2")), format!("0x{}", word("3"))],
        "data": "0x",
    }));
    let (url, _) = fake_rpc::serve(c).await;
    let d = Dirs::new("token-base-nft");
    let err = run(
        &d,
        &[
            "token",
            "base",
            &token.checksum(),
            "--rpc",
            &url,
            "--transfers",
            "5",
        ],
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("NFT collection"), "{err}");
}

#[tokio::test]
async fn base_moves_on_from_a_busy_endpoint() {
    let (token, c) = base_fixture();
    let (good, _) = fake_rpc::serve(c).await;
    let (busy, hits) = fake_rpc::serve_busy().await;
    let rpc = mycylic::rpc::Rpc::with_fallbacks(&[&busy, &good], std::time::Duration::ZERO, 8453)
        .unwrap()
        .with_retries(0);
    let data = mycylic::baserpc::fetch(&rpc, token, 5, 50).await.unwrap();
    assert_eq!(data.transfers.len(), 50);
    assert_eq!(
        data.api, good,
        "the source names only the endpoint that answered"
    );
    assert_eq!(rpc.url(), good, "and it stays there");
    let asked = hits.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(asked, 1, "the busy one was asked once, then left");
}

#[tokio::test]
async fn base_skips_an_endpoint_on_another_chain() {
    let (token, c) = base_fixture();
    let mut wrong = Chain::new(1); // Ethereum mainnet's id, though it holds the same data
    wrong.logs = c.logs.clone();
    wrong.calls = c.calls.clone();
    let (wrong, wrong_chain) = fake_rpc::serve(wrong).await;
    let (good, _) = fake_rpc::serve(c).await;
    let rpc = mycylic::rpc::Rpc::with_fallbacks(&[&wrong, &good], std::time::Duration::ZERO, 8453)
        .unwrap();
    let data = mycylic::baserpc::fetch(&rpc, token, 5, 50).await.unwrap();
    assert_eq!(data.api, good);
    assert_eq!(
        wrong_chain.lock().unwrap().get_logs_calls,
        0,
        "nothing was read from the wrong chain"
    );
}
