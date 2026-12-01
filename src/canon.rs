//! Canonical JSON: RFC 8785 (the JSON Canonicalization Scheme), with numbers held within ±2^53.
//!
//! - Keys are sorted by their UTF-16 code units, as RFC 8785 says. That is byte order for every key
//!   below U+E000, so for ASCII keys it is plain sorting.
//! - No whitespace, and strings carry only the escapes JSON requires (serde_json writes those).
//! - Numbers are IEEE 754 doubles, written as ECMAScript writes them (RFC 8785 §3.2.2.3): `52`,
//!   `91.6`, `0.000001`, `5e-324`. So `52.0` and `5.2e1` are both written `52`.
//! - Every number lies within ±2^53, where a double still holds every integer. A larger count or
//!   amount belongs in a decimal string, as token balances are (see [`crate::num`]).
//! - Irie's zen versions keep to integers (Irie's `docs/proposals/zen.md` §4). The zen reader holds
//!   them to that itself, so one writer checks both.
//!
//! The writer sorts keys itself rather than trusting `serde_json::Map` to be a `BTreeMap`: any crate
//! in the build that turns on serde_json's `preserve_order` feature would silently change that.
//! Reading a number back to the same double needs serde_json's `float_roundtrip`, which `Cargo.toml`
//! turns on: without it, serde_json may read a long decimal one bit off.

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha512};

use crate::{Context, Result, bail};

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
        Value::Number(n) => out.extend_from_slice(number(n)?.as_bytes()),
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

/// A number's canonical text. An integer keeps its digits; any other number is the double it was
/// read as, written as ECMAScript writes it.
fn number(n: &serde_json::Number) -> Result<String> {
    let safe = match (n.as_i64(), n.as_u64(), n.as_f64()) {
        (Some(i), _, _) => i.unsigned_abs() <= MAX_INT,
        (None, Some(u), _) => u <= MAX_INT,
        (None, None, Some(f)) => f.abs() <= MAX_INT as f64,
        _ => false,
    };
    if !safe {
        bail!("canonical JSON keeps numbers within ±2^53, and found {n}");
    }
    match n.as_f64() {
        Some(f) if n.is_f64() => es_number(f),
        _ => Ok(n.to_string()),
    }
}

/// A double as ECMAScript's Number::toString writes it (ECMA-262 §7.1.12.1), as RFC 8785 §3.2.2.3
/// requires: the fewest digits that read back as the same double, the closest when several are as
/// short, and the even one on a tie. They are written plain from 10^-6 up to 10^21, and as `1e+21`
/// or `1.5e-7` past that.
pub fn es_number(x: f64) -> Result<String> {
    if !x.is_finite() {
        bail!("JSON has no {x}");
    }
    if x == 0.0 {
        return Ok("0".into()); // and minus zero
    }
    // serde_json writes doubles with Ryu, which picks those digits, ties to even included. (Rust's
    // own `{:e}` rounds a tie up: 1424953923781206.25 comes out …206.3, not …206.2.)
    let ryu = serde_json::Number::from_f64(x.abs())
        .context(|| format!("JSON has no {x}"))?
        .to_string();
    let (digits, n) = decimal(&ryu).context(|| format!("reading {ryu} back"))?;
    let k = digits.len() as i32;
    // x is 0.digits × 10^n, with k digits.
    let mut s = String::with_capacity(32);
    if x < 0.0 {
        s.push('-');
    }
    if k <= n && n <= 21 {
        s.push_str(&digits);
        s.extend(std::iter::repeat_n('0', (n - k) as usize));
    } else if 0 < n && n <= 21 {
        let (whole, frac) = digits.split_at(n as usize);
        s.push_str(whole);
        s.push('.');
        s.push_str(frac);
    } else if -6 < n && n <= 0 {
        s.push_str("0.");
        s.extend(std::iter::repeat_n('0', n.unsigned_abs() as usize));
        s.push_str(&digits);
    } else {
        let (first, rest) = digits.split_at(1);
        s.push_str(first);
        if !rest.is_empty() {
            s.push('.');
            s.push_str(rest);
        }
        let e = n - 1;
        s.push('e');
        s.push(if e < 0 { '-' } else { '+' });
        s.push_str(&e.unsigned_abs().to_string());
    }
    Ok(s)
}

/// A positive decimal such as `91.6`, `1e23` or `1.5e-7` as its significant digits (no leading or
/// trailing zeros) and n, where the number is 0.digits × 10^n.
fn decimal(text: &str) -> Option<(String, i32)> {
    let (mantissa, exp) = match text.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i32>().ok()?),
        None => (text, 0),
    };
    let (whole, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if !(whole.bytes().chain(frac.bytes())).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let all = format!("{whole}{frac}");
    let lead = all.len() - all.trim_start_matches('0').len();
    let digits = all.trim_matches('0');
    if digits.is_empty() {
        return None;
    }
    // The first significant digit sits at 10^(whole.len() - lead - 1 + exp).
    let n = i32::try_from(whole.len()).ok()? - i32::try_from(lead).ok()? + exp;
    Some((digits.to_string(), n))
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

    /// Text in, canonical text out.
    fn canonical(text: &str) -> String {
        let v: Value = serde_json::from_str(text).unwrap();
        String::from_utf8(to_vec(&v).unwrap()).unwrap()
    }

    #[test]
    fn numbers_within_2_to_the_53() {
        assert_eq!(
            to_vec(&json!({"a": 1.5, "b": -2})).unwrap(),
            br#"{"a":1.5,"b":-2}"#
        );
        assert_eq!(to_vec(&json!([1u64 << 53])).unwrap(), b"[9007199254740992]");
        assert_eq!(
            to_vec(&json!([-(1i64 << 53)])).unwrap(),
            b"[-9007199254740992]"
        );
        assert_eq!(
            to_vec(&json!([9_007_199_254_740_992.0])).unwrap(),
            b"[9007199254740992]"
        );
        assert!(to_vec(&json!([(1u64 << 53) + 1])).is_err());
        assert!(to_vec(&json!([-(1i64 << 53) - 1])).is_err());
        assert!(to_vec(&json!([u64::MAX])).is_err());
        // A double past 2^53 would be written as digits that read back as an integer past it.
        for big in ["1e16", "-1e16", "1e21", "1e300", "18446744073709551616"] {
            let v: Value = serde_json::from_str(big).unwrap();
            let e = to_vec(&v).unwrap_err().to_string();
            assert!(e.contains("within ±2^53"), "{big}: {e}");
        }
    }

    #[test]
    fn numbers_are_written_as_ecmascript_writes_them() {
        for (given, written) in [
            ("52.0", "52"),
            ("5.2e1", "52"),
            ("-0.0", "0"),
            ("91.6", "91.6"),
            ("0.05", "0.05"),
            ("1.125", "1.125"),
            ("124.3", "124.3"),
            ("1E-7", "1e-7"),
            ("0.000001", "0.000001"),
            ("123456789.5e-3", "123456.7895"),
            ("0.1", "0.1"),
            ("1.7976931348623157e-300", "1.7976931348623157e-300"),
        ] {
            assert_eq!(canonical(given), written, "{given}");
        }
        assert!(es_number(f64::NAN).is_err());
        assert!(es_number(f64::INFINITY).is_err());
    }

    /// RFC 8785 Appendix B's samples, each also what V8 writes (§3.2.2.3 names V8 as a reference).
    #[test]
    fn rfc8785_number_samples() {
        for (bits, written) in [
            (0x0000000000000000_u64, "0"),
            (0x8000000000000000, "0"),
            (0x0000000000000001, "5e-324"),
            (0x8000000000000001, "-5e-324"),
            (0x7fefffffffffffff, "1.7976931348623157e+308"),
            (0xffefffffffffffff, "-1.7976931348623157e+308"),
            (0x4340000000000000, "9007199254740992"),
            (0xc340000000000000, "-9007199254740992"),
            (0x4430000000000000, "295147905179352830000"),
            (0x44b52d02c7e14af5, "9.999999999999997e+22"),
            (0x44b52d02c7e14af6, "1e+23"),
            (0x44b52d02c7e14af7, "1.0000000000000001e+23"),
            (0x444b1ae4d6e2ef4e, "999999999999999700000"),
            (0x444b1ae4d6e2ef4f, "999999999999999900000"),
            (0x444b1ae4d6e2ef50, "1e+21"),
            (0x3eb0c6f7a0b5ed8c, "9.999999999999997e-7"),
            (0x3eb0c6f7a0b5ed8d, "0.000001"),
            (0x41b3de4355555553, "333333333.3333332"),
            (0x41b3de4355555554, "333333333.33333325"),
            (0x41b3de4355555555, "333333333.3333333"),
            (0x41b3de4355555556, "333333333.3333334"),
            (0x41b3de4355555557, "333333333.33333343"),
            (0xbecbf647612f3696, "-0.0000033333333333333333"),
            (0x43143ff3c1cb0959, "1424953923781206.2"),
        ] {
            assert_eq!(
                es_number(f64::from_bits(bits)).unwrap(),
                written,
                "{bits:016x}"
            );
        }
        assert!(
            es_number(f64::from_bits(0x7fffffffffffffff)).is_err(),
            "NaN"
        );
        assert!(
            es_number(f64::from_bits(0x7ff0000000000000)).is_err(),
            "Infinity"
        );
    }

    /// What is written reads back as the same double, and writes the same again: what makes a
    /// version's bytes check against its hash. Doubles of every size, and decimals as people write
    /// them, such as 91.6.
    #[test]
    fn numbers_read_back_exactly() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for i in 0..40_000 {
            let r = next();
            let x = if i % 2 == 0 {
                f64::from_bits(r)
            } else {
                (r % 10_000_000) as f64 / 10f64.powi((r >> 40) as i32 % 9)
            };
            if !x.is_finite() || x.abs() > MAX_INT as f64 {
                continue;
            }
            let text = es_number(x).unwrap();
            let back: f64 = serde_json::from_str(&text).unwrap();
            let bits = |f: f64| (f + 0.0).to_bits(); // minus zero is written 0
            assert_eq!(bits(back), bits(x), "{text} read back as {back}");
            assert_eq!(canonical(&text), text);
        }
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
