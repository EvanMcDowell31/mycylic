//! `mycylic anchor`: another tool's SHA-512 name, such as Irie's zen head, on the fake test
//! network: that hash and nothing else, read back and verified.

use mycylic::anchor::Chunk;

use crate::common::{Dirs, run};
use crate::fake_rpc::{self, Chain};

const SEPOLIA: u64 = 84_532;
/// The newest version of the made-up zen in `fixtures/`.
const NEWEST: &str = "sha512:521c2c82014e805f6c00054ca17b7b5a36ce347afbe335f59a1e3f7249bc62ff95a49b3ae8110bbaea76d720ce01925c8459ef043889fb31939f597149e8f8d9";

#[tokio::test]
async fn anchors_a_hash_and_nothing_else() {
    let (url, chain) = fake_rpc::serve(Chain::new(SEPOLIA)).await;
    let a = Dirs::new("anchor-a");
    run(&a, &["address"]).await.unwrap();
    let out = run(&a, &["anchor", NEWEST, "--rpc", &url]).await.unwrap();
    assert!(
        out.starts_with(&format!(
            "on-chain: {NEWEST} on base-sepolia (its hash only)\n"
        )),
        "{out}"
    );
    let recorded = a.store().outside_anchors(NEWEST).unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].mode, "outside");
    let head = recorded[0].head().to_string();
    {
        let c = chain.lock().unwrap();
        let m = &c.mined[&head];
        let hash: [u8; 64] = hex::decode(&NEWEST[7..]).unwrap().try_into().unwrap();
        assert_eq!(
            m.signed.tx.data,
            Chunk::outside(hash).encode(),
            "the calldata header with the hash in it, and nothing else"
        );
        assert_eq!(m.signed.tx.to, Some(m.from), "sent to itself");
        assert_eq!(m.signed.tx.value, 0, "with zero value");
        assert_eq!(m.signed.tx.chain_id, SEPOLIA);
    }
    assert!(a.store().refs().unwrap().is_empty(), "no version, no ref");

    let out = run(&a, &["verify", NEWEST, "--rpc", &url]).await.unwrap();
    assert!(
        out.starts_with("ok: ") && out.contains("(its hash only)"),
        "{out}"
    );

    // An empty store reads it back as an outside hash, and keeps nothing.
    let b = Dirs::new("anchor-b");
    let out = run(&b, &["fetch", &head, "--rpc", &url]).await.unwrap();
    assert!(
        out.starts_with(&format!(
            "{head} anchors an outside hash, and nothing else: {NEWEST}\n"
        )),
        "{out}"
    );
    assert!(!b.store().root().exists(), "fetch kept nothing");
    let out = run(&a, &["fetch", &head, "--rpc", &url]).await.unwrap();
    assert!(out.contains("this store recorded that anchor"), "{out}");

    // Once is enough, unless asked again; the name may come in upper case.
    let seen = chain.lock().unwrap().raw_seen;
    let out = run(&a, &["anchor", &NEWEST.to_uppercase(), "--rpc", &url])
        .await
        .unwrap();
    assert!(out.contains("already on base-sepolia"), "{out}");
    assert_eq!(chain.lock().unwrap().raw_seen, seen);
    run(&a, &["anchor", NEWEST, "--again", "--rpc", &url])
        .await
        .unwrap();
    assert_eq!(a.store().outside_anchors(NEWEST).unwrap().len(), 2);
    let out = run(&a, &["verify", NEWEST, "--rpc", &url]).await.unwrap();
    assert_eq!(out.lines().count(), 2, "{out}");
}

#[tokio::test]
async fn refuses_what_is_not_a_sha512_name_or_not_the_test_network() {
    let (url, chain) = fake_rpc::serve(Chain::new(SEPOLIA)).await;
    let a = Dirs::new("anchor-refuse");
    run(&a, &["address"]).await.unwrap();
    let bare = &NEWEST[7..];
    let version = format!("0x{bare}");
    let short = format!("sha512:{}", &bare[..64]);
    let sha256 = format!("sha256:{}", &bare[..64]);
    for (bad, says) in [
        (bare, "not a SHA-512 name"),
        (short.as_str(), "not a SHA-512 name"),
        (sha256.as_str(), "not a SHA-512 name"),
        (version.as_str(), "mycylic publish --hash-only"),
        ("sha512:zz", "not a SHA-512 name"),
    ] {
        let err = run(&a, &["anchor", bad, "--rpc", &url])
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains(says), "{bad}: {err}");
    }
    let err = run(&a, &["anchor", NEWEST, "--network", "base", "--rpc", &url])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("base is a mainnet"), "{err}");
    let err = run(&a, &["verify", NEWEST, "--rpc", &url])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("never anchored from here"), "{err}");
    assert_eq!(
        chain.lock().unwrap().raw_seen,
        0,
        "nothing reached the node"
    );

    // A node on another chain gets nothing signed or sent.
    let (other, mainnet) = fake_rpc::serve(Chain::new(8_453)).await;
    let err = run(&a, &["anchor", NEWEST, "--rpc", &other])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("is chain 8453"), "{err}");
    assert_eq!(mainnet.lock().unwrap().raw_seen, 0);
    assert!(a.store().outside_anchors(NEWEST).unwrap().is_empty());
}

#[tokio::test]
async fn an_empty_key_is_sent_to_a_faucet() {
    let mut c = Chain::new(SEPOLIA);
    c.funds = 0;
    let (url, chain) = fake_rpc::serve(c).await;
    let a = Dirs::new("anchor-unfunded");
    run(&a, &["address"]).await.unwrap();
    let err = run(&a, &["anchor", NEWEST, "--rpc", &url])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("faucet"), "{err}");
    assert_eq!(chain.lock().unwrap().raw_seen, 0);
    assert!(a.store().outside_anchors(NEWEST).unwrap().is_empty());
}
