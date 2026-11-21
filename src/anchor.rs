//! How a version rides in calldata: the `MYCY` layout, format 2.
//!
//! ```text
//! offset  bytes  field
//! 0       4      "MYCY"
//! 4       1      format (2)
//! 5       1      flags: bit 0 = hash-only; bit 1 = outside, a hash another tool hands over
//!                (such as Irie's zen head), with bit 0 and no parent; bit 2 is kept for
//!                compression; the rest are 0
//! 6       2      chunk index i, big-endian, from 0
//! 8       2      chunk count n
//! 10      64     version hash, SHA-512
//! 74      64     parent hash (zeros when there is none)
//! 138     32·k   in the last chunk only (k = n − 1): the hashes of the transactions before it,
//!                keccak-256 as Ethereum names transactions
//! …       …      payload: chunk i of the canonical JSON (nothing when hash-only)
//! ```
//!
//! A big graph goes out as several transactions with consecutive nonces. The last one, the head,
//! lists the others; transaction hashes are known before sending, so it can. And since a nonce is
//! mined only after every nonce before it, a mined head means every chunk is on the chain.
//!
//! An outside anchor is one transaction holding the header alone: its version field is the other
//! tool's SHA-512 hash, and nothing else of it goes on the chain.
//!
//! Format 1 (keccak-256 names, 32-byte fields) was never put on a chain, so only format 2 is read.

use crate::{Result, bail};

pub const MAGIC: [u8; 4] = *b"MYCY";
pub const FORMAT: u8 = 2;
pub const HASH_ONLY: u8 = 0x01;
/// Another tool's hash, not a Mycylic version: always with [`HASH_ONLY`], and with no parent.
pub const OUTSIDE: u8 = 0x02;
/// Bytes before the chunk list and payload.
pub const HEADER: usize = 138;
/// Payload bytes per transaction: under the 128 KiB that geth's and reth's pools take, with room
/// for the header and the chunk list. Base also caps a transaction at 2^24 gas (EIP-7825); 100 kB
/// of calldata costs at most about 4.1 M under EIP-7623's floor.
pub const CHUNK: usize = 100_000;
pub const MAX_CHUNKS: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub flags: u8,
    pub index: u16,
    pub count: u16,
    pub version: [u8; 64],
    pub parent: Option<[u8; 64]>,
    /// In the last chunk: the transaction hashes of chunks `0..count-1`.
    pub earlier: Vec<[u8; 32]>,
    pub payload: Vec<u8>,
}

impl Chunk {
    /// An outside anchor: `hash` (such as Irie's zen head) and nothing else.
    pub fn outside(hash: [u8; 64]) -> Chunk {
        Chunk {
            flags: HASH_ONLY | OUTSIDE,
            index: 0,
            count: 1,
            version: hash,
            parent: None,
            earlier: Vec::new(),
            payload: Vec::new(),
        }
    }

    pub fn hash_only(&self) -> bool {
        self.flags & HASH_ONLY != 0
    }

    pub fn is_outside(&self) -> bool {
        self.flags & OUTSIDE != 0
    }

    pub fn is_head(&self) -> bool {
        self.index + 1 == self.count
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(HEADER + 32 * self.earlier.len() + self.payload.len());
        b.extend_from_slice(&MAGIC);
        b.push(FORMAT);
        b.push(self.flags);
        b.extend_from_slice(&self.index.to_be_bytes());
        b.extend_from_slice(&self.count.to_be_bytes());
        b.extend_from_slice(&self.version);
        b.extend_from_slice(&self.parent.unwrap_or([0; 64]));
        for h in &self.earlier {
            b.extend_from_slice(h);
        }
        b.extend_from_slice(&self.payload);
        b
    }

    pub fn decode(data: &[u8]) -> Result<Chunk> {
        if data.len() < HEADER || data[..4] != MAGIC {
            bail!("not a Mycylic transaction: its calldata does not start with MYCY");
        }
        if data[4] != FORMAT {
            bail!(
                "this transaction uses Mycylic calldata format {}, and this Mycylic reads only {FORMAT}",
                data[4]
            );
        }
        let flags = data[5];
        if flags & !(HASH_ONLY | OUTSIDE) != 0 {
            bail!("unknown Mycylic flags {flags:#04x}");
        }
        let index = u16::from_be_bytes([data[6], data[7]]);
        let count = u16::from_be_bytes([data[8], data[9]]);
        if count == 0 || index >= count || usize::from(count) > MAX_CHUNKS {
            bail!("bad chunk numbering: {index} of {count}");
        }
        let wide = |at: usize| -> [u8; 64] {
            let mut w = [0u8; 64];
            w.copy_from_slice(&data[at..at + 64]);
            w
        };
        let (version, parent) = (wide(10), wide(74));
        let mut at = HEADER;
        let mut earlier = Vec::new();
        if index + 1 == count {
            let k = usize::from(count) - 1;
            if data.len() < at + 32 * k {
                bail!("the head chunk is too short to list {k} earlier chunks");
            }
            for _ in 0..k {
                let mut h = [0u8; 32];
                h.copy_from_slice(&data[at..at + 32]);
                earlier.push(h);
                at += 32;
            }
        }
        let c = Chunk {
            flags,
            index,
            count,
            version,
            parent: (parent != [0; 64]).then_some(parent),
            earlier,
            payload: data[at..].to_vec(),
        };
        if c.hash_only() && (count != 1 || !c.payload.is_empty()) {
            bail!("a hash-only anchor is one transaction with no payload");
        }
        if c.is_outside() && (!c.hash_only() || c.parent.is_some()) {
            bail!("an outside anchor is hash-only and has no parent");
        }
        if !c.hash_only() && c.payload.is_empty() {
            bail!("chunk {index} of {count} carries no payload");
        }
        Ok(c)
    }
}

/// Splits a version's canonical bytes into chunks (the head's list is filled in when signing).
pub fn plan(
    version: [u8; 64],
    parent: Option<[u8; 64]>,
    canonical: &[u8],
    hash_only: bool,
) -> Result<Vec<Chunk>> {
    let one = |flags, index, count, payload: &[u8]| Chunk {
        flags,
        index,
        count,
        version,
        parent,
        earlier: Vec::new(),
        payload: payload.to_vec(),
    };
    if hash_only {
        return Ok(vec![one(HASH_ONLY, 0, 1, &[])]);
    }
    if canonical.is_empty() {
        bail!("there is nothing to publish");
    }
    let n = canonical.len().div_ceil(CHUNK);
    if n > MAX_CHUNKS {
        bail!(
            "this graph is {} bytes, {n} transactions, more than the {MAX_CHUNKS} Mycylic sends at \
             once: publish it with --hash-only, or graph fewer --transfers",
            canonical.len()
        );
    }
    Ok(canonical
        .chunks(CHUNK)
        .enumerate()
        .map(|(i, p)| one(0, i as u16, n as u16, p))
        .collect())
}

/// Joins chunks back into the canonical bytes, checking they belong together and are in order.
pub fn reassemble(chunks: &[Chunk]) -> Result<Vec<u8>> {
    let Some(head) = chunks.last() else {
        bail!("no chunks");
    };
    let mut out = Vec::new();
    for (i, c) in chunks.iter().enumerate() {
        if usize::from(c.index) != i
            || c.count != head.count
            || usize::from(c.count) != chunks.len()
            || c.version != head.version
            || c.parent != head.parent
            || c.flags != head.flags
        {
            bail!("chunk {i} does not belong with the others");
        }
        out.extend_from_slice(&c.payload);
    }
    Ok(out)
}

/// The gas a transaction with this calldata costs before it runs: the larger of the standard
/// cost (21000 + 4 per zero byte + 16 per other byte) and EIP-7623's floor (21000 + 10 per token,
/// a zero byte being one token and another byte four).
pub fn intrinsic_gas(data: &[u8]) -> u64 {
    let zeros = data.iter().filter(|&&b| b == 0).count() as u64;
    let other = data.len() as u64 - zeros;
    let standard = 21_000 + 4 * zeros + 16 * other;
    let floor = 21_000 + 10 * (zeros + 4 * other);
    standard.max(floor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_round_trips() {
        let c = Chunk {
            flags: 0,
            index: 2,
            count: 3,
            version: [7; 64],
            parent: Some([9; 64]),
            earlier: vec![[1; 32], [2; 32]],
            payload: b"{\"a\":1}".to_vec(),
        };
        let b = c.encode();
        assert_eq!(&b[..4], b"MYCY");
        assert_eq!(&b[4..10], &[2, 0, 0, 2, 0, 3]);
        assert_eq!(b.len(), HEADER + 64 + 7);
        assert_eq!(Chunk::decode(&b).unwrap(), c);

        let mid = Chunk {
            index: 1,
            earlier: vec![],
            parent: None,
            ..c.clone()
        };
        let b = mid.encode();
        assert_eq!(&b[74..138], &[0; 64], "no parent is written as zeros");
        assert_eq!(Chunk::decode(&b).unwrap(), mid);
    }

    #[test]
    fn plans_and_reassembles() {
        let bytes: Vec<u8> = (0..250_001u32).map(|i| (i % 251) as u8 + 1).collect();
        let chunks = plan([3; 64], None, &bytes, false).unwrap();
        assert_eq!(chunks.len(), 3);
        assert!(chunks.iter().all(|c| c.count == 3));
        assert_eq!(chunks[2].payload.len(), 50_001);
        assert_eq!(reassemble(&chunks).unwrap(), bytes);

        let mut swapped = chunks.clone();
        swapped.swap(0, 1);
        assert!(reassemble(&swapped).is_err());

        let h = plan([3; 64], Some([4; 64]), &bytes, true).unwrap();
        assert_eq!(h.len(), 1);
        assert!(h[0].hash_only() && h[0].payload.is_empty());
        assert_eq!(Chunk::decode(&h[0].encode()).unwrap(), h[0]);
    }

    #[test]
    fn an_outside_anchor_is_the_header_alone() {
        let c = Chunk::outside([5; 64]);
        let b = c.encode();
        assert_eq!(b.len(), HEADER);
        assert_eq!(&b[4..10], &[2, 0x03, 0, 0, 0, 1]);
        assert_eq!(&b[10..74], &[5; 64]);
        assert_eq!(&b[74..], &[0; 64]);
        let back = Chunk::decode(&b).unwrap();
        assert!(back.is_outside() && back.hash_only() && back.is_head());
        assert_eq!(back, c);

        let mut no_hash_only = b.clone();
        no_hash_only[5] = OUTSIDE;
        assert!(Chunk::decode(&no_hash_only).is_err());
        let mut with_parent = b.clone();
        with_parent[100] = 1;
        assert!(Chunk::decode(&with_parent).is_err());
        let mut compressed = b.clone();
        compressed[5] |= 0x04;
        assert!(Chunk::decode(&compressed).is_err());
    }

    #[test]
    fn refuses_what_is_not_ours() {
        assert!(Chunk::decode(b"").is_err());
        assert!(Chunk::decode(&[0u8; 100]).is_err());
        let mut b = plan([3; 64], None, b"{}", false).unwrap()[0].encode();
        b[4] = 1; // keccak-named format 1 was never published, so it isn't read
        assert!(
            Chunk::decode(&b)
                .unwrap_err()
                .to_string()
                .contains("format 1")
        );
        let too_big = vec![1u8; CHUNK * MAX_CHUNKS + 1];
        assert!(plan([3; 64], None, &too_big, false).is_err());
    }

    #[test]
    fn biggest_chunk_fits_the_pool_and_the_gas_cap() {
        let worst = HEADER + 32 * (MAX_CHUNKS - 1) + CHUNK;
        assert!(
            worst < 128 * 1024 - 1024,
            "room for the rest of the transaction"
        );
        assert!(intrinsic_gas(&vec![0xff; worst]) < 1 << 24);
        assert_eq!(intrinsic_gas(&[]), 21_000);
        assert_eq!(intrinsic_gas(&[0, 1]), 21_000 + 10 * (1 + 4));
    }
}
