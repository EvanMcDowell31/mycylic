//! Amounts as decimal strings of base units: exact, any size, never floats.

use std::cmp::Ordering;

/// Parses a decimal of base units into canonical form (digits only, no leading zeros), or None.
pub fn canonical(s: &str) -> Option<String> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let t = s.trim_start_matches('0');
    Some(if t.is_empty() { "0".into() } else { t.into() })
}

/// Whether `s` is already a canonical decimal.
pub fn is_canonical(s: &str) -> bool {
    canonical(s).as_deref() == Some(s)
}

/// Orders two canonical decimals by value.
pub fn cmp(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

/// Adds two canonical decimals.
pub fn add(a: &str, b: &str) -> String {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut out = Vec::with_capacity(a.len().max(b.len()) + 1);
    let (mut i, mut j, mut carry) = (a.len(), b.len(), 0u8);
    while i > 0 || j > 0 || carry > 0 {
        let mut d = carry;
        if i > 0 {
            i -= 1;
            d += a[i] - b'0';
        }
        if j > 0 {
            j -= 1;
            d += b[j] - b'0';
        }
        out.push(b'0' + d % 10);
        carry = d / 10;
    }
    out.reverse();
    let s = String::from_utf8(out).unwrap_or_default();
    if s.is_empty() { "0".into() } else { s }
}

/// `part` as basis points of `whole`, rounded down and capped at 10000; None when `whole` is zero.
///
/// Both are cut to the whole's 34 leading digits first, so `part × 10000` fits a u128 and the
/// answer is the same on every machine.
pub fn bps(part: &str, whole: &str) -> Option<u32> {
    if whole == "0" {
        return None;
    }
    if cmp(part, whole) != Ordering::Less {
        return Some(10_000);
    }
    let cut = whole.len().saturating_sub(34);
    let w: u128 = whole[..whole.len() - cut].parse().ok()?;
    let p: u128 = if part.len() > cut {
        part[..part.len() - cut].parse().ok()?
    } else {
        0
    };
    Some((p * 10_000 / w) as u32)
}

/// A `0x` hex quantity of any length (as JSON-RPC sends) as a canonical decimal.
pub fn hex_to_dec(hex: &str) -> Option<String> {
    let h = hex.strip_prefix("0x").or_else(|| hex.strip_prefix("0X"))?;
    if h.is_empty() || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let head = h.len() % 8;
    let mut limbs: Vec<u32> = Vec::with_capacity(h.len() / 8 + 1);
    if head > 0 {
        limbs.push(u32::from_str_radix(&h[..head], 16).ok()?);
    }
    for k in (head..h.len()).step_by(8) {
        limbs.push(u32::from_str_radix(&h[k..k + 8], 16).ok()?);
    }
    // Divide by 10^9 until nothing is left; the remainders are the decimal digits, nine at a time.
    let mut groups: Vec<u32> = Vec::new();
    loop {
        let lead = limbs.iter().take_while(|&&l| l == 0).count();
        limbs.drain(..lead);
        if limbs.is_empty() {
            break;
        }
        let mut rem: u64 = 0;
        for l in limbs.iter_mut() {
            let cur = (rem << 32) | u64::from(*l);
            *l = (cur / 1_000_000_000) as u32;
            rem = cur % 1_000_000_000;
        }
        groups.push(rem as u32);
    }
    let Some(top) = groups.pop() else {
        return Some("0".into());
    };
    let mut s = top.to_string();
    for g in groups.iter().rev() {
        s.push_str(&format!("{g:09}"));
    }
    Some(s)
}

/// A canonical decimal of base units shown in whole tokens: `format_units("1234500…", 18, 2)` is
/// "1,234.5". Fractions are cut, not rounded, to at most `max_frac` places.
pub fn format_units(v: &str, decimals: u32, max_frac: usize) -> String {
    let d = decimals as usize;
    let padded = if v.len() <= d {
        format!("{}{v}", "0".repeat(d + 1 - v.len()))
    } else {
        v.to_string()
    };
    let (int, frac) = padded.split_at(padded.len() - d);
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let frac: String = frac.chars().take(max_frac).collect();
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        grouped
    } else {
        format!("{grouped}.{frac}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_forms() {
        assert_eq!(canonical("000120").as_deref(), Some("120"));
        assert_eq!(canonical("0000").as_deref(), Some("0"));
        assert_eq!(canonical("").as_deref(), None);
        assert_eq!(canonical("-1").as_deref(), None);
        assert_eq!(canonical("1.5").as_deref(), None);
        assert!(is_canonical("0") && is_canonical("10") && !is_canonical("010"));
    }

    #[test]
    fn adds_past_any_machine_word() {
        assert_eq!(add("0", "0"), "0");
        assert_eq!(add("999", "1"), "1000");
        let max_u256 =
            "115792089237316195423570985008687907853269984665640564039457584007913129639935";
        assert_eq!(
            add(max_u256, "1"),
            "115792089237316195423570985008687907853269984665640564039457584007913129639936"
        );
    }

    #[test]
    fn orders_by_value() {
        assert_eq!(cmp("9", "10"), Ordering::Less);
        assert_eq!(cmp("20", "19"), Ordering::Greater);
        assert_eq!(cmp("7", "7"), Ordering::Equal);
    }

    #[test]
    fn basis_points() {
        assert_eq!(bps("1", "0"), None);
        assert_eq!(bps("0", "100"), Some(0));
        assert_eq!(bps("1", "3"), Some(3333));
        assert_eq!(bps("5", "5"), Some(10_000));
        assert_eq!(bps("6", "5"), Some(10_000));
        // UNI's timelock: 262,247,996.3 of 1,000,000,000 is 26.22%.
        assert_eq!(
            bps(
                "262247996305835021033106178",
                "1000000000000000000000000000"
            ),
            Some(2622)
        );
        // Wider than u128: the leading digits decide.
        let whole = format!("4{}", "0".repeat(59));
        let part = format!("1{}", "0".repeat(59));
        assert_eq!(bps(&part, &whole), Some(2500));
    }

    #[test]
    fn hex_quantities() {
        assert_eq!(hex_to_dec("0x0").as_deref(), Some("0"));
        assert_eq!(hex_to_dec("0x2105").as_deref(), Some("8453"));
        assert_eq!(
            hex_to_dec("0xde0b6b3a7640000").as_deref(),
            Some("1000000000000000000")
        );
        assert_eq!(
            hex_to_dec("0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff")
                .as_deref(),
            Some("115792089237316195423570985008687907853269984665640564039457584007913129639935")
        );
        assert_eq!(hex_to_dec("0x").as_deref(), None);
        assert_eq!(hex_to_dec("12").as_deref(), None);
        assert_eq!(hex_to_dec("0xzz").as_deref(), None);
    }

    #[test]
    fn whole_tokens() {
        assert_eq!(format_units("1234500000000000000000", 18, 2), "1,234.5");
        assert_eq!(format_units("5", 18, 4), "0");
        assert_eq!(format_units("5", 2, 4), "0.05");
        assert_eq!(format_units("1000000", 0, 2), "1,000,000");
        assert_eq!(format_units("123456789", 6, 6), "123.456789");
    }
}
