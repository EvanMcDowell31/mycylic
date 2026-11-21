//! Canonical JSON: RFC 8785 (the JSON Canonicalization Scheme) for integers within ±2^53.
//!
//! - Keys are sorted by their UTF-16 code units, as RFC 8785 says. That is byte order for every key
//!   below U+E000, so for ASCII keys it is plain sorting.
//! - No whitespace, and strings carry only the escapes JSON requires (serde_json writes those).
//! - Numbers are integers within ±2^53, where every RFC 8785 writer gives the same digits. Irie's
//!   zen versions keep the same rule (Irie's `docs/proposals/zen.md` §4), so one writer checks both.
//!
//! The writer sorts keys itself rather than trusting `serde_json::Map` to be a `BTreeMap`: any crate
//! in the build that turns on serde_json's `preserve_order` feature would silently change that.

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha512};

use crate::{Result, bail};

/// The canonical bytes of any serializable value.
pub fn to_vec<T: Serialize>(v: &T) -> Result<Vec<u8>> {
    let value = serde_json::to_value(v)?;
    let mut out = Vec::new();
    write(&value, &mut out)?;
    Ok(out)
}

/// SHA-512 of some bytes, as `0x`-hex: how a version is named. SHA-512 is CNSA 2.0's hash, and a
/// quantum computer can at most halve its strength (Grover), which leaves 256 bits for preimages.
pub fn hash_hex(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(sha512(bytes)))
}

pub fn sha512(bytes: &[u8]) -> [u8; 64] {
    Sha512::digest(bytes).into()
}

/// SHA-512 of some bytes as an OCI-style digest, `sha512:` and 128 hex digits: how Irie names its
/// versions, and how Mycylic names what it reads from them, such as a zen's state.
pub fn digest(bytes: &[u8]) -> String {
    format!("sha512:{}", hex::encode(sha512(bytes)))
}

/// `sha512:` and 128 lower-case hex digits.
pub fn is_digest(s: &str) -> bool {
    s.strip_prefix("sha512:").is_some_and(|h| {
        h.len() == 128
            && h.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// 2^53: past it, an IEEE 754 double (what RFC 8785 numbers are) skips integers.
const MAX_INT: u64 = 1 << 53;

fn write(v: &Value, out: &mut Vec<u8>) -> Result<()> {
    match v {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Value::Number(n) => {
            let safe = match (n.as_i64(), n.as_u64()) {
                (Some(i), _) => i.unsigned_abs() <= MAX_INT,
                (None, Some(u)) => u <= MAX_INT,
                _ => bail!("canonical JSON has no floats, and found {n}"),
            };
            if !safe {
                bail!("canonical JSON keeps integers within ±2^53, and found {n}");
            }
            out.extend_from_slice(n.to_string().as_bytes());
        }
        Value::String(s) => serde_json::to_writer(&mut *out, s)?,
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write(item, out)?;
            }
            out.push(b']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push(b'{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                serde_json::to_writer(&mut *out, k)?;
                out.push(b':');
                write(&map[k], out)?;
            }
            out.push(b'}');
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sorts_keys_at_every_depth_and_drops_whitespace() {
        let v = json!({"b": 1, "a": {"z": [3, {"y": null, "x": true}], "c": "é\"\n"}});
        assert_eq!(
            String::from_utf8(to_vec(&v).unwrap()).unwrap(),
            r#"{"a":{"c":"é\"\n","z":[3,{"x":true,"y":null}]},"b":1}"#
        );
    }

    /// FIPS 180-2's published examples for SHA-512.
    #[test]
    fn sha512_vectors() {
        assert_eq!(
            hash_hex(b"abc"),
            "0xddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        assert_eq!(
            hash_hex(b""),
            "0xcf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
        );
    }

    #[test]
    fn digests() {
        let d = digest(b"abc");
        assert!(d.starts_with("sha512:ddaf35a1") && is_digest(&d));
        assert!(!is_digest(&d.to_uppercase()));
        assert!(!is_digest(&hash_hex(b"abc")));
        assert!(!is_digest(&d[..100]));
    }

    #[test]
    fn refuses_floats_and_unsafe_integers() {
        assert!(to_vec(&json!({"a": 1.5})).is_err());
        assert!(to_vec(&json!({"a": -2})).is_ok());
        assert_eq!(to_vec(&json!([1u64 << 53])).unwrap(), b"[9007199254740992]");
        assert_eq!(
            to_vec(&json!([-(1i64 << 53)])).unwrap(),
            b"[-9007199254740992]"
        );
        assert!(to_vec(&json!([(1u64 << 53) + 1])).is_err());
        assert!(to_vec(&json!([-(1i64 << 53) - 1])).is_err());
        assert!(to_vec(&json!([u64::MAX])).is_err());
    }

    /// RFC 8785 §3.2.3: keys sort by UTF-16 code units, so the emoji (a surrogate pair, D83D)
    /// comes before U+FB33, though its UTF-8 bytes sort after.
    #[test]
    fn rfc8785_key_order() {
        let v: Value = serde_json::from_str(
            r#"{"\u20ac":"Euro Sign","\r":"Carriage Return","\ufb33":"Hebrew Letter Dalet With Dagesh","1":"One","\ud83d\ude00":"Emoji: Grinning Face","\u0080":"Control","\u00f6":"Latin Small Letter O With Diaeresis"}"#,
        )
        .unwrap();
        let out = String::from_utf8(to_vec(&v).unwrap()).unwrap();
        let values: Vec<&str> = out.split('"').skip(3).step_by(4).collect();
        assert_eq!(
            values,
            [
                "Carriage Return",
                "One",
                "Control",
                "Latin Small Letter O With Diaeresis",
                "Euro Sign",
                "Emoji: Grinning Face",
                "Hebrew Letter Dalet With Dagesh"
            ]
        );
        // U+0080 is written as itself: RFC 8785 escapes only what JSON must.
        assert!(out.starts_with("{\"\\r\":\"Carriage Return\",\"1\":\"One\",\"\u{80}\":"));
    }

    /// RFC 8785 §3.2.2.2: only the escapes JSON requires, lower-case hex, and `/` left alone.
    #[test]
    fn rfc8785_strings() {
        let v: Value =
            serde_json::from_str(r#"["\u20ac$\u000F\u000aA'\u0042\u0022\u005c\\\"\/"]"#).unwrap();
        assert_eq!(
            String::from_utf8(to_vec(&v).unwrap()).unwrap(),
            r#"["€$\u000f\nA'B\"\\\\\"/"]"#
        );
    }
}
