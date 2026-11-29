//! Fractional-index order keys for siblings (same scheme Logseq uses for `:block/order`).
//!
//! A key is an integer part (head char encodes its length) plus an optional base-62 fraction.
//! Plain byte comparison of two keys gives their order, and a new key can always be generated
//! between any two existing keys, so inserting or moving a block rewrites only that block.

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const SMALLEST_INT: &str = "A00000000000000000000000000";

fn digit(c: u8) -> usize {
    match c {
        b'0'..=b'9' => (c - b'0') as usize,
        b'A'..=b'Z' => (c - b'A') as usize + 10,
        b'a'..=b'z' => (c - b'a') as usize + 36,
        _ => 0,
    }
}

fn int_len(head: u8) -> usize {
    match head {
        b'a'..=b'z' => (head - b'a') as usize + 2,
        b'A'..=b'Z' => (b'Z' - head) as usize + 2,
        _ => 1,
    }
}

fn int_part(key: &str) -> &str {
    &key[..int_len(key.as_bytes()[0]).min(key.len())]
}

/// Midpoint of two fractions (`b == None` means "1").
fn midpoint(a: &[u8], b: Option<&[u8]>) -> Vec<u8> {
    let b = b.filter(|b| !b.is_empty());
    if let Some(b) = b {
        let mut n = 0;
        while n < b.len() && a.get(n).copied().unwrap_or(b'0') == b[n] {
            n += 1;
        }
        if n > 0 {
            let mut out = b[..n].to_vec();
            out.extend(midpoint(a.get(n..).unwrap_or(&[]), Some(&b[n..])));
            return out;
        }
    }
    let da = a.first().map_or(0, |&c| digit(c));
    let db = b.map_or(62, |b| digit(b[0]));
    if db - da > 1 {
        vec![DIGITS[(da + db).div_ceil(2)]]
    } else if let Some(b) = b.filter(|b| b.len() > 1) {
        vec![b[0]]
    } else {
        let mut out = vec![DIGITS[da]];
        out.extend(midpoint(a.get(1..).unwrap_or(&[]), None));
        out
    }
}

fn increment_int(x: &str) -> Option<String> {
    let (head, mut digs) = (x.as_bytes()[0], x.as_bytes()[1..].to_vec());
    for d in digs.iter_mut().rev() {
        let next = digit(*d) + 1;
        if next < 62 {
            *d = DIGITS[next];
            return Some(format!("{}{}", head as char, String::from_utf8_lossy(&digs)));
        }
        *d = b'0';
    }
    match head {
        b'Z' => Some("a0".into()),
        b'z' => None,
        _ => {
            let h = head + 1;
            if h > b'a' {
                digs.push(b'0');
            } else {
                digs.pop();
            }
            Some(format!("{}{}", h as char, String::from_utf8_lossy(&digs)))
        }
    }
}

fn decrement_int(x: &str) -> Option<String> {
    let (head, mut digs) = (x.as_bytes()[0], x.as_bytes()[1..].to_vec());
    for d in digs.iter_mut().rev() {
        let v = digit(*d);
        if v > 0 {
            *d = DIGITS[v - 1];
            return Some(format!("{}{}", head as char, String::from_utf8_lossy(&digs)));
        }
        *d = b'z';
    }
    match head {
        b'a' => Some("Zz".into()),
        b'A' => None,
        _ => {
            let h = head - 1;
            if h < b'Z' {
                digs.push(b'z');
            } else {
                digs.pop();
            }
            Some(format!("{}{}", h as char, String::from_utf8_lossy(&digs)))
        }
    }
}

/// Returns a key strictly between `a` and `b` (`None` = open end).
/// If `a >= b` (corrupt input) it degrades to a key after `a` instead of panicking.
pub fn key_between(a: Option<&str>, b: Option<&str>) -> String {
    let a = a.filter(|s| !s.is_empty());
    let b = b.filter(|s| !s.is_empty());
    match (a, b) {
        (None, None) => "a0".into(),
        (None, Some(b)) => {
            let ib = int_part(b);
            if ib == SMALLEST_INT {
                let frac = midpoint(&[], Some(&b.as_bytes()[ib.len()..]));
                return format!("{ib}{}", String::from_utf8_lossy(&frac));
            }
            if ib < b {
                return ib.to_string();
            }
            decrement_int(ib).unwrap_or_else(|| format!("{ib}0V"))
        }
        (Some(a), None) => after(a),
        (Some(a), Some(b)) if a >= b => after(a),
        (Some(a), Some(b)) => {
            let (ia, ib) = (int_part(a), int_part(b));
            let (fa, fb) = (&a.as_bytes()[ia.len()..], &b.as_bytes()[ib.len()..]);
            if ia == ib {
                return format!("{ia}{}", String::from_utf8_lossy(&midpoint(fa, Some(fb))));
            }
            match increment_int(ia) {
                Some(i) if i.as_str() < b => i,
                _ => format!("{ia}{}", String::from_utf8_lossy(&midpoint(fa, None))),
            }
        }
    }
}

fn after(a: &str) -> String {
    let ia = int_part(a);
    increment_int(ia).unwrap_or_else(|| {
        let frac = midpoint(&a.as_bytes()[ia.len()..], None);
        format!("{ia}{}", String::from_utf8_lossy(&frac))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vectors() {
        assert_eq!(key_between(None, None), "a0");
        assert_eq!(key_between(Some("a0"), None), "a1");
        assert_eq!(key_between(None, Some("a0")), "Zz");
        assert_eq!(key_between(Some("a0"), Some("a1")), "a0V");
        assert_eq!(key_between(Some("az"), None), "b00");
        assert_eq!(key_between(None, Some("b00")), "az");
    }

    #[test]
    fn stays_sorted_under_appends_prepends_and_repeated_splits() {
        // Appends and prepends.
        let mut keys = vec![key_between(None, None)];
        for _ in 0..500 {
            keys.push(key_between(keys.last().map(String::as_str), None));
            keys.insert(0, key_between(None, keys.first().map(String::as_str)));
        }
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        // Worst case for fractions: always insert right after the first key.
        for _ in 0..200 {
            let k = key_between(Some(&keys[0]), Some(&keys[1]));
            assert!(keys[0] < k && k < keys[1]);
            keys.insert(1, k);
        }
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
    }
}
