//! The networks Mycylic writes to. Only Base Sepolia, the test network, until the owner's own
//! wallet and their go (M2).

use crate::{Result, bail};

#[derive(Debug, PartialEq, Eq)]
pub struct Network {
    pub name: &'static str,
    pub chain_id: u64,
    /// Its public JSON-RPC endpoint.
    pub rpc: &'static str,
    /// Its explorer, for links to transactions.
    pub explorer: &'static str,
}

pub const BASE_SEPOLIA: Network = Network {
    name: "base-sepolia",
    chain_id: 84_532,
    rpc: "https://sepolia.base.org",
    explorer: "https://base-sepolia.blockscout.com",
};

/// The networks that may be written to. A mainnet never goes in this list without the owner.
pub const WRITABLE: &[&Network] = &[&BASE_SEPOLIA];

impl Network {
    pub fn by_name(name: &str) -> Result<&'static Network> {
        if let Some(n) = WRITABLE.iter().find(|n| n.name == name) {
            return Ok(*n);
        }
        match name {
            "base" | "base-mainnet" | "eth" | "ethereum" | "mainnet" => bail!(
                "{name} is a mainnet: Mycylic writes only to base-sepolia until the owner's wallet and go"
            ),
            _ => bail!("unknown network {name:?}: use base-sepolia"),
        }
    }

    /// The network with this chain id, if it may be written to.
    pub fn by_chain_id(id: u64) -> Option<&'static Network> {
        WRITABLE.iter().copied().find(|n| n.chain_id == id)
    }

    pub fn tx_url(&self, hash: &str) -> String {
        format!("{}/tx/{hash}", self.explorer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_test_network_is_writable() {
        assert_eq!(Network::by_name("base-sepolia").unwrap().chain_id, 84_532);
        for mainnet in ["base", "eth", "mainnet"] {
            let err = Network::by_name(mainnet).unwrap_err().to_string();
            assert!(err.contains("mainnet"), "{err}");
        }
        assert!(Network::by_chain_id(8453).is_none(), "Base mainnet");
        assert!(Network::by_chain_id(1).is_none(), "Ethereum mainnet");
        assert_eq!(
            BASE_SEPOLIA.tx_url("0xab"),
            "https://base-sepolia.blockscout.com/tx/0xab"
        );
    }
}
