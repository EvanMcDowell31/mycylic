//! Ethereum basics: keccak-256 and addresses with EIP-55 checksums.

use std::fmt;

use sha3::{Digest, Keccak256};

use crate::{Result, bail};

/// keccak-256, the hash Ethereum uses everywhere (not NIST SHA3-256, which pads differently).
pub fn keccak256(data: &[u8]) -> [u8; 32] {
    Keccak256::digest(data).into()
}

/// Strips `0x` and decodes hex.
pub fn unhex(s: &str) -> Result<Vec<u8>> {
    let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"));
    let Some(h) = h else {
        bail!("{s:?} is not 0x-hex");
    };
    Ok(hex::decode(h)?)
}

/// Decodes a `0x`-hex 32-byte hash.
pub fn hash32(s: &str) -> Result<[u8; 32]> {
    let b = unhex(s)?;
    match <[u8; 32]>::try_from(b.as_slice()) {
        Ok(h) => Ok(h),
        Err(_) => bail!("{s:?} is not a 32-byte hash"),
    }
}

/// Decodes a `0x`-hex 64-byte hash, as versions are named.
pub fn hash64(s: &str) -> Result<[u8; 64]> {
    let b = unhex(s)?;
    match <[u8; 64]>::try_from(b.as_slice()) {
        Ok(h) => Ok(h),
        Err(_) => bail!("{s:?} is not a 64-byte hash"),
    }
}

/// A 20-byte account address.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Address(pub [u8; 20]);

impl Address {
    /// Reads `0x` and 40 hex digits. Mixed case must carry a valid EIP-55 checksum; all lower or
    /// all upper case carries none and is taken as written.
    pub fn parse(s: &str) -> Result<Address> {
        let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"));
        let Some(h) = h.filter(|h| h.len() == 40) else {
            bail!("{s:?} is not an address (0x and 40 hex digits)");
        };
        let bytes = match hex::decode(h) {
            Ok(b) => b,
            Err(_) => bail!("{s:?} is not an address (0x and 40 hex digits)"),
        };
        let mut a = [0u8; 20];
        a.copy_from_slice(&bytes);
        let a = Address(a);
        let mixed =
            h.bytes().any(|c| c.is_ascii_uppercase()) && h.bytes().any(|c| c.is_ascii_lowercase());
        if mixed && a.checksum()[2..] != *h {
            bail!("{s} has a bad EIP-55 checksum; check it was copied whole");
        }
        Ok(a)
    }

    /// `0x` and lower-case hex: how node ids are written.
    pub fn lower(&self) -> String {
        format!("0x{}", hex::encode(self.0))
    }

    /// The EIP-55 mixed-case form, as explorers show it.
    pub fn checksum(&self) -> String {
        let lower = hex::encode(self.0);
        let h = keccak256(lower.as_bytes());
        let mut out = String::with_capacity(42);
        out.push_str("0x");
        for (i, c) in lower.chars().enumerate() {
            let nibble = if i % 2 == 0 {
                h[i / 2] >> 4
            } else {
                h[i / 2] & 0x0f
            };
            out.push(if nibble >= 8 {
                c.to_ascii_uppercase()
            } else {
                c
            });
        }
        out
    }

    /// `0x1f98…F984`: a short label for an address with no name.
    pub fn short(&self) -> String {
        let c = self.checksum();
        format!("{}…{}", &c[..6], &c[38..])
    }

    pub fn is_zero(&self) -> bool {
        self.0 == [0; 20]
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.checksum())
    }
}

impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.checksum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keccak_vectors() {
        assert_eq!(
            hex::encode(keccak256(b"")),
            "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470"
        );
        // The ERC-20 Transfer event's topic.
        assert_eq!(
            hex::encode(keccak256(b"Transfer(address,address,uint256)")),
            "ddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef"
        );
    }

    #[test]
    fn eip55_vectors() {
        // From EIP-55 itself.
        for s in [
            "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed",
            "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359",
            "0xdbF03B407c01E7cD3CBea99509d93f8DDDC8C6FB",
            "0xD1220A0cf47c7B9Be7A2E6BA89F429762e7b9aDb",
        ] {
            let a = Address::parse(&s.to_lowercase()).unwrap();
            assert_eq!(a.checksum(), s);
            assert_eq!(Address::parse(s).unwrap(), a);
        }
    }

    #[test]
    fn refuses_bad_addresses() {
        assert!(Address::parse("0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAeD").is_err()); // one case flipped
        assert!(Address::parse("5aaeb6053f3e94c9b9a09f33669435e7ef1beaed").is_err());
        assert!(Address::parse("0x5aaeb6053f3e94c9b9a09f33669435e7ef1bea").is_err());
        assert!(Address::parse("0xzzaeb6053f3e94c9b9a09f33669435e7ef1beaed").is_err());
    }

    #[test]
    fn short_labels() {
        let uni = Address::parse("0x1f9840a85d5aF5bf1D1762F925BDADdC4201F984").unwrap();
        assert_eq!(uni.short(), "0x1f98…F984");
        assert_eq!(uni.lower(), "0x1f9840a85d5af5bf1d1762f925bdaddc4201f984");
    }
}
