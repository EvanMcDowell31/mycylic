//! publish, fetch and verify against the fake node: the same hash out as in, whatever the size.

use crate::common::{Dirs, put_synthetic, run};
use crate::fake_rpc::{self, Chain};

const SEPOLIA: u64 = 84_532;

#[tokio::test]
async fn publish_then_fetch_gives_the_same_hash() {
    let (url, chain) = fake_rpc::serve(Chain::new(SEPOLIA)).await;
    let a = Dirs::new("pub-a");
    let hash = put_synthetic(&a, "eth-syn", 1500, 900);
    let size = a.store().bytes(&hash).unwrap().len();
    assert!(
        size > 3 * mycylic::anchor::CHUNK,
        "big enough for several chunks: {size}"
    );

    run(&a, &["address"]).await.unwrap();
    let out = run(&a, &["publish", "eth-syn", "--rpc", &url])
        .await
        .unwrap();
    assert!(out.contains("on-chain: "), "{out}");
    let anchors = a.store().anchors(&hash).unwrap();
    assert_eq!(anchors.len(), 1);
    let anchor = &anchors[0];
    assert_eq!(anchor.txs.len(), size.div_ceil(mycylic::anchor::CHUNK));
    assert_eq!(
        (anchor.network.as_str(), anchor.mode.as_str()),
        ("base-sepolia", "full")
    );
    {
        let c = chain.lock().unwrap();
        for h in &anchor.txs {
            let m = &c.mined[h];
            assert_eq!(m.signed.tx.to, Some(m.from), "sent to itself");
            assert_eq!(m.signed.tx.value, 0, "with zero value");
            assert_eq!(m.signed.tx.chain_id, SEPOLIA);
        }
    }

    // A second, empty store rebuilds it from the chain alone.
    let b = Dirs::new("pub-b");
    let out = run(
        &b,
        &["fetch", anchor.head(), "--rpc", &url, "--name", "rebuilt"],
    )
    .await
    .unwrap();
    assert!(out.contains("the hash matches"), "{out}");
    assert_eq!(b.store().resolve(Some("rebuilt")).unwrap().0, hash);
    assert_eq!(
        b.store().bytes(&hash).unwrap(),
        a.store().bytes(&hash).unwrap()
    );
    assert_eq!(b.store().anchors(&hash).unwrap()[0].txs, anchor.txs);

    let out = run(&a, &["verify", "--rpc", &url]).await.unwrap();
    assert!(out.starts_with("ok: "), "{out}");

    // Publishing again sends nothing, unless asked.
    let seen = chain.lock().unwrap().raw_seen;
    let out = run(&a, &["publish", "eth-syn", "--rpc", &url])
        .await
        .unwrap();
    assert!(out.contains("already on base-sepolia"), "{out}");
    assert_eq!(chain.lock().unwrap().raw_seen, seen);

    let log = run(&a, &["log"]).await.unwrap();
    assert!(log.contains(&format!("version {hash} (eth-syn)")), "{log}");
    assert!(log.contains("on-chain base-sepolia (full"), "{log}");
}

#[tokio::test]
async fn hash_only_sends_the_hash_and_parent() {
    let (url, chain) = fake_rpc::serve(Chain::new(SEPOLIA)).await;
    let a = Dirs::new("hash-a");
    let hash = put_synthetic(&a, "eth-syn", 40, 30);
    run(&a, &["address"]).await.unwrap();
    run(&a, &["publish", "--hash-only", "--rpc", &url])
        .await
        .unwrap();
    let anchor = a.store().anchors(&hash).unwrap().remove(0);
    assert_eq!((anchor.mode.as_str(), anchor.txs.len()), ("hash-only", 1));
    let calldata = chain.lock().unwrap().mined[anchor.head()]
        .signed
        .tx
        .data
        .clone();
    assert_eq!(
        calldata.len(),
        mycylic::anchor::HEADER,
        "no graph in the calldata"
    );

    let b = Dirs::new("hash-b");
    let out = run(&b, &["fetch", anchor.head(), "--rpc", &url])
        .await
        .unwrap();
    assert!(
        out.contains(&format!("anchors version {hash} by its hash only")),
        "{out}"
    );
    assert!(out.contains("doesn't hold it"), "{out}");
    let out = run(&a, &["fetch", anchor.head(), "--rpc", &url])
        .await
        .unwrap();
    assert!(out.contains("its hash is confirmed"), "{out}");
    assert!(
        run(&a, &["verify", "--rpc", &url])
            .await
            .unwrap()
            .starts_with("ok: ")
    );
}

#[tokio::test]
async fn refuses_a_node_that_is_not_the_test_network() {
    let (url, chain) = fake_rpc::serve(Chain::new(8453)).await; // Base mainnet's chain id
    let a = Dirs::new("mainnet");
    put_synthetic(&a, "eth-syn", 10, 10);
    run(&a, &["address"]).await.unwrap();
    let err = run(&a, &["publish", "--rpc", &url])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("is chain 8453, not base-sepolia"), "{err}");
    assert_eq!(chain.lock().unwrap().raw_seen, 0, "nothing was sent");
    let err = run(&a, &["publish", "--network", "base"])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("mainnet"), "{err}");
}

#[tokio::test]
async fn an_empty_key_is_sent_to_a_faucet() {
    let mut empty = Chain::new(SEPOLIA);
    empty.funds = 0;
    let (url, chain) = fake_rpc::serve(empty).await;
    let a = Dirs::new("unfunded");
    put_synthetic(&a, "eth-syn", 10, 10);
    let err = run(&a, &["publish", "--rpc", &url])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("mycylic address"), "no key yet: {err}");
    run(&a, &["address"]).await.unwrap();
    let err = run(&a, &["publish", "--rpc", &url])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("faucet"), "{err}");
    assert_eq!(chain.lock().unwrap().raw_seen, 0);
}

#[tokio::test]
async fn a_node_that_lies_is_caught() {
    let (url, chain) = fake_rpc::serve(Chain::new(SEPOLIA)).await;
    let a = Dirs::new("liar");
    let hash = put_synthetic(&a, "eth-syn", 700, 400);
    run(&a, &["address"]).await.unwrap();
    run(&a, &["publish", "--rpc", &url]).await.unwrap();
    let anchor = a.store().anchors(&hash).unwrap().remove(0);
    assert!(anchor.txs.len() >= 2);

    let err = run(&a, &["fetch", &anchor.txs[0], "--rpc", &url])
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("chunk 1 of"),
        "a middle chunk points to the head: {err}"
    );

    {
        let mut c = chain.lock().unwrap();
        let mut data = c.mined[&anchor.txs[0]].signed.tx.data.clone();
        let last = data.len() - 2;
        data[last] ^= 0x01;
        c.tamper.insert(anchor.txs[0].clone(), data);
    }
    let b = Dirs::new("liar-b");
    let err = run(&b, &["fetch", anchor.head(), "--rpc", &url])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("hash to"), "{err}");
    assert!(!b.store().has(&hash), "nothing false is stored");
    let err = run(&a, &["verify", "--rpc", &url])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("hash to"), "{err}");
}
