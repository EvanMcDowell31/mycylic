//! Canonical JSON: keys sorted by their bytes, no whitespace, integers only.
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

fn write(v: &Value, out: &mut Vec<u8>) -> Result<()> {
    match v {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Value::Number(n) => {
            if n.is_f64() {
                bail!("canonical JSON has no floats, and found {n}");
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
            keys.sort();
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
    fn refuses_floats() {
        assert!(to_vec(&json!({"a": 1.5})).is_err());
        assert!(to_vec(&json!({"a": -2})).is_ok());
    }
}
