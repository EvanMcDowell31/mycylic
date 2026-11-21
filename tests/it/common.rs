//! What the integration tests share: throwaway folders, running the CLI, made-up token data.

use std::path::PathBuf;

use mycylic::cli::Env;
use mycylic::eth::Address;
use mycylic::graph::{
    Account, Chain, Holder, HoldersBasis, TokenData, TokenInfo, Transfer, token_graph,
};
use mycylic::store::Store;

/// A working directory (for `.mycylic/`) and a config folder (for the key), removed on drop.
pub struct Dirs {
    root: PathBuf,
    pub env: Env,
}

impl Dirs {
    pub fn new(tag: &str) -> Dirs {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("mycylic-it-{tag}-{}-{nanos}", std::process::id()));
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        Dirs {
            env: Env {
                cwd,
                config_dir: root.join("config"),
                // Never the real Irie: a test that needs one sets a fake.
                irie: None,
            },
            root,
        }
    }

    pub fn store(&self) -> Store {
        self.env.store()
    }
}

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Runs `mycylic ARGS` in these folders and returns what it printed.
pub async fn run(d: &Dirs, args: &[&str]) -> mycylic::Result<String> {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let mut out = Vec::new();
    mycylic::cli::run(&args, &d.env, &mut out).await?;
    Ok(String::from_utf8(out).unwrap())
}

pub fn address(i: u64) -> Address {
    let mut a = [0x11u8; 20];
    a[..8].copy_from_slice(&(i + 1).to_be_bytes());
    Address(a)
}

/// A made-up token: `accounts` addresses passing amounts around in `transfers` transfers.
pub fn synthetic(transfers: u64, accounts: u64) -> TokenData {
    let account = |i: u64| Account {
        address: Some(address(i)),
        contract: i.is_multiple_of(7),
        label: i.is_multiple_of(5).then(|| format!("label-{i}")),
        tags: if i.is_multiple_of(11) {
            vec!["exchange".into()]
        } else {
            vec![]
        },
    };
    TokenData {
        token: TokenInfo {
            chain: Chain::Eth,
            address: address(1_000_000),
            name: "Synthetic".into(),
            symbol: "SYN".into(),
            decimals: 18,
            supply: "1000000000000000000000000".into(),
            holders_total: Some(accounts),
        },
        holders: (0..accounts.min(50))
            .map(|i| Holder {
                account: account(i),
                balance: ((accounts - i) * 1_000_000_000_000_000).to_string(),
            })
            .collect(),
        holders_basis: HoldersBasis::Top,
        transfers: (0..transfers)
            .map(|k| Transfer {
                from: account(k * 7 % accounts),
                to: account((k * 13 + 1) % accounts),
                value: ((k % 97 + 1) * 1_000_000_000_000).to_string(),
                time: 1_700_000_000 + k as i64 * 12,
                block: 20_000_000 + k,
                log_index: k % 4,
                tx: format!("0x{k:064x}"),
            })
            .collect(),
        api: "https://example.test/api/v2".into(),
    }
}

/// Saves a synthetic graph under `name` (and HEAD); returns its hash.
pub fn put_synthetic(d: &Dirs, name: &str, transfers: u64, accounts: u64) -> String {
    let v = token_graph(
        &synthetic(transfers, accounts),
        None,
        "2026-11-21T00:00:00Z".into(),
    )
    .unwrap();
    let s = d.store();
    let h = s.put(&v).unwrap();
    s.set_ref(name, &h).unwrap();
    s.set_head(name).unwrap();
    h
}
