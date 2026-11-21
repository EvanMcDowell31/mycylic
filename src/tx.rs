//! EIP-1559 (type 2) transactions: built, signed, hashed, decoded, and their sender recovered.
//!
//! Signing is k256's RFC 6979 with low-S (EIP-2), so a key and a transaction always give the same
//! bytes, which the published vectors in the tests check exactly.

use k256::ecdsa::{RecoveryId, Signature, SigningKey, VerifyingKey};

use crate::eth::{Address, keccak256};
use crate::rlp::{self, Item};
use crate::{Result, bail};

/// The EIP-2718 type byte of an EIP-1559 transaction.
pub const TYPE: u8 = 0x02;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Eip1559 {
    pub chain_id: u64,
    pub nonce: u64,
    pub max_priority_fee_per_gas: u128,
    pub max_fee_per_gas: u128,
    pub gas_limit: u64,
    /// None creates a contract; Mycylic always names its own address.
    pub to: Option<Address>,
    pub value: u128,
    pub data: Vec<u8>,
    /// Kept as RLP so a decoded transaction encodes back to the same bytes. Mycylic sends none.
    pub access_list: Vec<Item>,
}

impl Eip1559 {
    fn fields(&self) -> Vec<Item> {
        vec![
            Item::uint(self.chain_id.into()),
            Item::uint(self.nonce.into()),
            Item::uint(self.max_priority_fee_per_gas),
            Item::uint(self.max_fee_per_gas),
            Item::uint(self.gas_limit.into()),
            Item::bytes(self.to.map(|a| a.0.to_vec()).unwrap_or_default()),
            Item::uint(self.value),
            Item::bytes(self.data.clone()),
            Item::List(self.access_list.clone()),
        ]
    }

    /// keccak-256 of `0x02 ‖ rlp([chain_id, nonce, …, access_list])`: what the key signs.
    pub fn signing_hash(&self) -> [u8; 32] {
        let mut b = vec![TYPE];
        b.extend(rlp::encode(&Item::List(self.fields())));
        keccak256(&b)
    }

    pub fn sign(&self, key: &SigningKey) -> Signed {
        let (sig, recid) = key.sign_prehash_recoverable(&self.signing_hash());
        let (r, s) = sig.split_bytes();
        Signed {
            tx: self.clone(),
            y_parity: recid.is_y_odd(),
            r: r.into(),
            s: s.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed {
    pub tx: Eip1559,
    pub y_parity: bool,
    pub r: [u8; 32],
    pub s: [u8; 32],
}

impl Signed {
    /// The bytes `eth_sendRawTransaction` takes: `0x02 ‖ rlp([… , y_parity, r, s])`.
    pub fn raw(&self) -> Vec<u8> {
        let mut fields = self.tx.fields();
        fields.push(Item::uint(self.y_parity.into()));
        fields.push(Item::uint_bytes(&self.r));
        fields.push(Item::uint_bytes(&self.s));
        let mut b = vec![TYPE];
        b.extend(rlp::encode(&Item::List(fields)));
        b
    }

    /// The transaction hash: keccak-256 of the raw bytes, known before it is ever sent.
    pub fn hash(&self) -> [u8; 32] {
        keccak256(&self.raw())
    }

    pub fn hash_hex(&self) -> String {
        format!("0x{}", hex::encode(self.hash()))
    }

    pub fn decode(raw: &[u8]) -> Result<Signed> {
        let Some((&TYPE, body)) = raw.split_first() else {
            bail!("not an EIP-1559 transaction (its type byte is not 0x02)");
        };
        let item = rlp::decode(body)?;
        let f = item.as_list()?;
        if f.len() != 12 {
            bail!(
                "an EIP-1559 transaction has 12 fields, this has {}",
                f.len()
            );
        }
        let to = match f[5].as_bytes()? {
            [] => None,
            b if b.len() == 20 => {
                let mut a = [0u8; 20];
                a.copy_from_slice(b);
                Some(Address(a))
            }
            _ => bail!("the `to` field is not an address"),
        };
        let y = f[9].as_uint()?;
        if y > 1 {
            bail!("y parity must be 0 or 1");
        }
        Ok(Signed {
            tx: Eip1559 {
                chain_id: f[0].as_u64()?,
                nonce: f[1].as_u64()?,
                max_priority_fee_per_gas: f[2].as_uint()?,
                max_fee_per_gas: f[3].as_uint()?,
                gas_limit: f[4].as_u64()?,
                to,
                value: f[6].as_uint()?,
                data: f[7].as_bytes()?.to_vec(),
                access_list: f[8].as_list()?.to_vec(),
            },
            y_parity: y == 1,
            r: f[10].as_word()?,
            s: f[11].as_word()?,
        })
    }

    /// Who signed it, recovered from the signature. High-S signatures are refused (EIP-2).
    pub fn sender(&self) -> Result<Address> {
        let Ok(sig) = Signature::from_scalars(self.r, self.s) else {
            bail!("the signature's r or s is out of range");
        };
        if sig.normalize_s() != sig {
            bail!("the signature has a high s, which EIP-2 forbids");
        }
        let recid = RecoveryId::new(self.y_parity, false);
        match VerifyingKey::recover_from_prehash(&self.tx.signing_hash(), &sig, recid) {
            Ok(vk) => Ok(address_of(&vk)),
            Err(_) => bail!("no public key fits this signature"),
        }
    }
}

/// The address of a public key: the last 20 bytes of keccak-256 of its uncompressed point.
pub fn address_of(vk: &VerifyingKey) -> Address {
    let point = vk.to_sec1_point(false);
    let h = keccak256(&point.as_bytes()[1..]);
    let mut a = [0u8; 20];
    a.copy_from_slice(&h[12..]);
    Address(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(hex32: &str) -> SigningKey {
        SigningKey::from_slice(&hex::decode(hex32).unwrap()).unwrap()
    }

    /// EIP-155's worked example (a legacy transaction): checks RLP, keccak and k256's RFC 6979
    /// signing against r, s and v given there. Its key is the EIP's, public, and holds nothing.
    #[test]
    fn eip155_example() {
        let to = Address::parse("0x3535353535353535353535353535353535353535").unwrap();
        let fields = vec![
            Item::uint(9),
            Item::uint(20_000_000_000),
            Item::uint(21_000),
            Item::bytes(to.0.to_vec()),
            Item::uint(1_000_000_000_000_000_000),
            Item::bytes(vec![]),
        ];
        let mut signing = fields.clone();
        signing.extend([Item::uint(1), Item::uint(0), Item::uint(0)]);
        let data = rlp::encode(&Item::List(signing));
        assert_eq!(
            hex::encode(&data),
            "ec098504a817c800825208943535353535353535353535353535353535353535880de0b6b3a764000080018080"
        );
        let hash = keccak256(&data);
        assert_eq!(
            hex::encode(hash),
            "daf5a779ae972f972197303d7b574746c7ef83eadac0f2791ad23db92e4c8e53"
        );
        let k = key("4646464646464646464646464646464646464646464646464646464646464646");
        let (sig, recid) = k.sign_prehash_recoverable(&hash);
        let (r, s) = sig.split_bytes();
        let v = 35 + 2 + u128::from(recid.is_y_odd());
        assert_eq!(v, 37);
        let mut signed = fields;
        signed.extend([Item::uint(v), Item::uint_bytes(&r), Item::uint_bytes(&s)]);
        assert_eq!(
            hex::encode(rlp::encode(&Item::List(signed))),
            "f86c098504a817c800825208943535353535353535353535353535353535353535880de0b6b3a76400008025a028ef61340bd939bc2195fe537567866003e1a15d3c71ff63e1590620aa636276a067cbe9d8997f761aecb703304b3800ccf555c9f3dc64214b297fb1966a3b6d83"
        );
    }

    /// Trust Wallet wallet-core's EIP-1559 ERC-20 signing test (commit 1e34cc2,
    /// TestEthereumTransactionSigner.kt): a public test key, an exact signed transaction.
    #[test]
    fn wallet_core_eip1559_vector() {
        let k = key("608dcb1742bb3fb7aec002074e3420e4fab7d00cced79ccdac53ed5b27138151");
        let mut data = hex::decode("a9059cbb").unwrap();
        data.extend([0u8; 12]);
        data.extend(hex::decode("5322b34c88ed0691971bf52a7047448f0f4efc84").unwrap());
        data.extend([0u8; 24]);
        data.extend(hex::decode("1bc16d674ec80000").unwrap());
        let tx = Eip1559 {
            chain_id: 1,
            nonce: 0,
            max_priority_fee_per_gas: 2_000_000_000,
            max_fee_per_gas: 3_000_000_000,
            gas_limit: 0x0130b9,
            to: Some(Address::parse("0x6b175474e89094c44da98b954eedeac495271d0f").unwrap()),
            value: 0,
            data,
            access_list: vec![],
        };
        let signed = tx.sign(&k);
        let want = "02f8b00180847735940084b2d05e00830130b9946b175474e89094c44da98b954eedeac495271d0f80b844a9059cbb0000000000000000000000005322b34c88ed0691971bf52a7047448f0f4efc840000000000000000000000000000000000000000000000001bc16d674ec80000c080a0adfcfdf98d4ed35a8967a0c1d78b42adb7c5d831cf5a3272654ec8f8bcd7be2ea011641e065684f6aa476f4fd250aa46cd0b44eccdb0a6e1650d658d1998684cdf";
        assert_eq!(hex::encode(signed.raw()), want);
        let back = Signed::decode(&hex::decode(want).unwrap()).unwrap();
        assert_eq!(back, signed);
        assert_eq!(back.sender().unwrap(), address_of(k.verifying_key()));
    }

    /// go-ethereum's Clef docs (commit 19d3f49, docs/_clef/apis.md): a signed EIP-1559
    /// transaction from 0xd1a9…fA27. Recovering its sender checks the signing hash and recovery.
    #[test]
    fn geth_clef_eip1559_vector() {
        let raw = hex::decode("02f891018085174876e80085174876e80083033333948a8eafb1cf62bfbeb1741769dae1a9dd4799619210a44401a6e40000000000000000000000000000000000000000000000000000000000000012c080a0c8b59180c6e0c154284402b52d772f1afcf8ec2d245cf75bfb3212ebe676135ba02c660aaebf92d5e314fc2ba4c70f018915d174c3c1fc6e4e38d00ebf1a5bb69f").unwrap();
        let tx = Signed::decode(&raw).unwrap();
        assert_eq!(tx.raw(), raw, "decodes and encodes back to the same bytes");
        assert_eq!(
            (tx.tx.chain_id, tx.tx.nonce, tx.tx.gas_limit, tx.tx.value),
            (1, 0, 0x33333, 0x10)
        );
        assert_eq!(
            tx.tx.to.unwrap().checksum(),
            "0x8A8eAFb1cf62BfBeb1741769DAE1a9dd47996192"
        );
        assert_eq!(
            tx.sender().unwrap().checksum(),
            "0xd1a9C60791e8440AEd92019a2C3f6c336ffefA27"
        );
    }

    #[test]
    fn refuses_tampered_and_high_s_signatures() {
        let k = key("4646464646464646464646464646464646464646464646464646464646464646");
        let tx = Eip1559 {
            chain_id: 84_532,
            nonce: 3,
            max_priority_fee_per_gas: 1_000_000,
            max_fee_per_gas: 2_000_000,
            gas_limit: 50_000,
            to: Some(address_of(k.verifying_key())),
            value: 0,
            data: b"MYCY".to_vec(),
            access_list: vec![],
        };
        let signed = tx.sign(&k);
        assert_eq!(signed.sender().unwrap(), address_of(k.verifying_key()));

        let mut other = signed.clone();
        other.tx.nonce = 4;
        assert_ne!(other.sender().unwrap(), address_of(k.verifying_key()));

        // n − s is the same signature with a high s: malleable, so refused.
        let n = hex::decode("fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141")
            .unwrap();
        let mut high = [0u8; 32];
        let mut borrow = 0i16;
        for i in (0..32).rev() {
            let d = i16::from(n[i]) - i16::from(signed.s[i]) - borrow;
            high[i] = d.rem_euclid(256) as u8;
            borrow = i16::from(d < 0);
        }
        let mut malleable = signed.clone();
        malleable.s = high;
        malleable.y_parity = !malleable.y_parity;
        assert!(
            malleable
                .sender()
                .unwrap_err()
                .to_string()
                .contains("high s")
        );

        assert!(Signed::decode(&[0x01, 0xc0]).is_err());
    }
}
