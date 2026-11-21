//! RLP, Ethereum's serialization, written by hand and checked against the published examples
//! (ethereum.org's RLP page, EIP-155, and the signed transactions in `tx.rs`).

use crate::{Result, bail};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Bytes(Vec<u8>),
    List(Vec<Item>),
}

impl Item {
    /// An unsigned integer: big-endian with no leading zeros, so zero is the empty string.
    pub fn uint(v: u128) -> Item {
        Item::Bytes(trim(&v.to_be_bytes()).to_vec())
    }

    /// A big-endian unsigned integer of any width, such as a signature's r or s.
    pub fn uint_bytes(be: &[u8]) -> Item {
        Item::Bytes(trim(be).to_vec())
    }

    pub fn bytes(b: impl Into<Vec<u8>>) -> Item {
        Item::Bytes(b.into())
    }

    pub fn as_bytes(&self) -> Result<&[u8]> {
        match self {
            Item::Bytes(b) => Ok(b),
            Item::List(_) => bail!("RLP: expected a string, found a list"),
        }
    }

    pub fn as_list(&self) -> Result<&[Item]> {
        match self {
            Item::List(l) => Ok(l),
            Item::Bytes(_) => bail!("RLP: expected a list, found a string"),
        }
    }

    /// An integer field, refusing leading zeros (they would give a second encoding of one value).
    pub fn as_uint(&self) -> Result<u128> {
        let b = self.as_bytes()?;
        if b.first() == Some(&0) {
            bail!("RLP: integer with a leading zero");
        }
        if b.len() > 16 {
            bail!("RLP: integer wider than 128 bits");
        }
        Ok(b.iter().fold(0u128, |acc, &x| (acc << 8) | u128::from(x)))
    }

    pub fn as_u64(&self) -> Result<u64> {
        match u64::try_from(self.as_uint()?) {
            Ok(v) => Ok(v),
            Err(_) => bail!("RLP: integer wider than 64 bits"),
        }
    }

    /// A 32-byte big-endian integer such as r or s, left-padded back to its width.
    pub fn as_word(&self) -> Result<[u8; 32]> {
        let b = self.as_bytes()?;
        if b.len() > 32 || b.first() == Some(&0) {
            bail!("RLP: bad 256-bit integer");
        }
        let mut w = [0u8; 32];
        w[32 - b.len()..].copy_from_slice(b);
        Ok(w)
    }
}

fn trim(be: &[u8]) -> &[u8] {
    let lead = be.iter().take_while(|&&b| b == 0).count();
    &be[lead..]
}

pub fn encode(item: &Item) -> Vec<u8> {
    let mut out = Vec::new();
    encode_into(item, &mut out);
    out
}

fn encode_into(item: &Item, out: &mut Vec<u8>) {
    match item {
        Item::Bytes(b) if b.len() == 1 && b[0] < 0x80 => out.push(b[0]),
        Item::Bytes(b) => {
            header(0x80, b.len(), out);
            out.extend_from_slice(b);
        }
        Item::List(items) => {
            let mut body = Vec::new();
            for i in items {
                encode_into(i, &mut body);
            }
            header(0xc0, body.len(), out);
            out.extend_from_slice(&body);
        }
    }
}

fn header(base: u8, len: usize, out: &mut Vec<u8>) {
    if len < 56 {
        out.push(base + len as u8);
    } else {
        let be = (len as u64).to_be_bytes();
        let be = trim(&be);
        out.push(base + 55 + be.len() as u8);
        out.extend_from_slice(be);
    }
}

/// Decodes exactly one item, refusing trailing bytes and every non-canonical form.
pub fn decode(bytes: &[u8]) -> Result<Item> {
    let (item, rest) = decode_one(bytes)?;
    if !rest.is_empty() {
        bail!("RLP: {} bytes after the item", rest.len());
    }
    Ok(item)
}

fn decode_one(b: &[u8]) -> Result<(Item, &[u8])> {
    let Some(&p) = b.first() else {
        bail!("RLP: nothing to decode");
    };
    match p {
        0x00..=0x7f => Ok((Item::Bytes(vec![p]), &b[1..])),
        0x80..=0xb7 => {
            let len = usize::from(p - 0x80);
            let body = take(b, 1, len)?;
            if len == 1 && body[0] < 0x80 {
                bail!("RLP: a single byte below 0x80 must be its own encoding");
            }
            Ok((Item::Bytes(body.to_vec()), &b[1 + len..]))
        }
        0xb8..=0xbf => {
            let ll = usize::from(p - 0xb7);
            let len = long_len(b, ll)?;
            let body = take(b, 1 + ll, len)?;
            Ok((Item::Bytes(body.to_vec()), &b[1 + ll + len..]))
        }
        0xc0..=0xf7 => {
            let len = usize::from(p - 0xc0);
            let body = take(b, 1, len)?;
            Ok((Item::List(decode_list(body)?), &b[1 + len..]))
        }
        0xf8..=0xff => {
            let ll = usize::from(p - 0xf7);
            let len = long_len(b, ll)?;
            let body = take(b, 1 + ll, len)?;
            Ok((Item::List(decode_list(body)?), &b[1 + ll + len..]))
        }
    }
}

fn long_len(b: &[u8], ll: usize) -> Result<usize> {
    let lb = take(b, 1, ll)?;
    if lb[0] == 0 {
        bail!("RLP: length with a leading zero");
    }
    if ll > 8 {
        bail!("RLP: length too long");
    }
    let len = lb.iter().fold(0u64, |acc, &x| (acc << 8) | u64::from(x));
    if len < 56 {
        bail!("RLP: a long form for a length under 56");
    }
    match usize::try_from(len) {
        Ok(l) => Ok(l),
        Err(_) => bail!("RLP: length too long"),
    }
}

fn take(b: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    match at.checked_add(len) {
        Some(end) if end <= b.len() => Ok(&b[at..end]),
        _ => bail!("RLP: an item runs past the end of its input"),
    }
}

fn decode_list(mut body: &[u8]) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    while !body.is_empty() {
        let (item, rest) = decode_one(body)?;
        items.push(item);
        body = rest;
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Item::{Bytes, List};

    fn s(x: &str) -> Item {
        Bytes(x.as_bytes().to_vec())
    }

    #[test]
    fn ethereum_org_examples() {
        let cases: Vec<(Item, Vec<u8>)> = vec![
            (s("dog"), vec![0x83, b'd', b'o', b'g']),
            (
                List(vec![s("cat"), s("dog")]),
                vec![0xc8, 0x83, b'c', b'a', b't', 0x83, b'd', b'o', b'g'],
            ),
            (s(""), vec![0x80]),
            (List(vec![]), vec![0xc0]),
            (Item::uint(0), vec![0x80]),
            (Bytes(vec![0x00]), vec![0x00]),
            (Bytes(vec![0x0f]), vec![0x0f]),
            (Bytes(vec![0x04, 0x00]), vec![0x82, 0x04, 0x00]),
            (Item::uint(1024), vec![0x82, 0x04, 0x00]),
            (
                List(vec![
                    List(vec![]),
                    List(vec![List(vec![])]),
                    List(vec![List(vec![]), List(vec![List(vec![])])]),
                ]),
                vec![0xc7, 0xc0, 0xc1, 0xc0, 0xc3, 0xc0, 0xc1, 0xc0],
            ),
        ];
        for (item, want) in cases {
            assert_eq!(encode(&item), want, "{item:?}");
            assert_eq!(decode(&want).unwrap(), item);
        }
        let lorem = "Lorem ipsum dolor sit amet, consectetur adipisicing elit";
        let enc = encode(&s(lorem));
        assert_eq!(&enc[..2], &[0xb8, 0x38]);
        assert_eq!(&enc[2..], lorem.as_bytes());
        // "a 1024 byte long string would be encoded as \xb9\x04\x00 followed by the string"
        let long = encode(&Bytes(vec![7u8; 1024]));
        assert_eq!(&long[..3], &[0xb9, 0x04, 0x00]);
        assert_eq!(decode(&long).unwrap(), Bytes(vec![7u8; 1024]));
    }

    #[test]
    fn refuses_non_canonical_and_broken_input() {
        for bad in [
            &[0x81, 0x05][..],   // a small byte wrapped in a header
            &[0xb8, 0x02, 1, 2], // long form for a short string
            &[0xb9, 0x00, 0x40], // length with a leading zero
            &[0x83, b'd', b'o'], // runs past the end
            &[0xc2, 0x80],       // list runs past the end
            &[0x80, 0x80],       // trailing bytes
            &[],                 // nothing
        ] {
            assert!(decode(bad).is_err(), "{bad:?}");
        }
        assert!(Bytes(vec![0, 1]).as_uint().is_err(), "leading zero");
        assert_eq!(Bytes(vec![1, 0]).as_uint().unwrap(), 256);
    }
}
