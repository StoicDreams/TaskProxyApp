//! Sort keys between neighbours, so moving an item rewrites only that item.
//!
//! A key is a string of base-62 digits (`0-9A-Za-z`, which sort in that order as bytes) read as a fraction after the
//! point: `"V"` is about a half, `"1"` is small, `"z"` is near one. Keys made here never end in `0`, so between any two
//! there's always another, found by [`key_between`] without touching other items' keys.

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

fn value(c: u8) -> usize {
    // A character outside the digits (a key typed by hand) counts as the nearest digit below it.
    DIGITS.iter().rposition(|&d| d <= c).unwrap_or(0)
}

fn digit(v: usize) -> char {
    DIGITS[v] as char
}

/// A key strictly between `a` and `b`, where `None` is the start (for `a`) or the end (for `b`) of the list.
///
/// With `a < b` (both made here, or digits not ending in `0`), the result is always strictly between them. If they
/// aren't in order (two branches gave two items the same key), the result goes just after `a`.
pub fn key_between(a: Option<&str>, b: Option<&str>) -> String {
    let lo = a.unwrap_or("");
    if let Some(b) = b
        && lo >= b
    {
        return just_after(lo);
    }
    let key = midpoint(lo.as_bytes(), b.map(str::as_bytes));
    let fits = key.as_str() > lo && b.is_none_or(|b| key.as_str() < b);
    if fits { key } else { just_after(lo) }
}

/// A key after `a` that sorts before any key greater than `a` that isn't longer than it.
fn just_after(a: &str) -> String {
    format!("{a}{}", digit(31))
}

/// (A loop, not a call for each digit: a key written by hand, or by a file from elsewhere, can be any length, and one
/// of 200,000 `z`s ran the stack out when the next item was made.)
fn midpoint(a: &[u8], b: Option<&[u8]>) -> String {
    let (mut a, mut b) = (a, b);
    let mut out = String::new();
    loop {
        if let Some(upper) = b {
            // The digits both share (a read with trailing zeros) are kept, and the rest split.
            let mut n = 0;
            while n < upper.len() && a.get(n).copied().unwrap_or(b'0') == upper[n] {
                n += 1;
            }
            if n > 0 {
                out.push_str(&String::from_utf8_lossy(&upper[..n]));
                a = a.get(n..).unwrap_or(&[]);
                b = Some(&upper[n..]);
            }
        }
        let da = a.first().map_or(0, |&c| value(c));
        let db = b.and_then(|b| b.first()).map_or(DIGITS.len(), |&c| value(c));
        if db > da + 1 {
            out.push(digit(da.midpoint(db)));
            return out;
        }
        match b {
            // b's first digit alone is between a and b.
            Some(upper) if upper.len() > 1 => {
                out.push(upper[0] as char);
                return out;
            }
            _ => {
                out.push(digit(da));
                a = a.get(1..).unwrap_or(&[]);
                b = None;
            }
        }
    }
}

/// `count` keys in order, spread out evenly, for a list made at once (an import): as few digits as hold them all, so
/// there's room between each two and the keys stay short however long the list.
pub fn keys_in_order(count: usize) -> Vec<String> {
    let base = DIGITS.len() as u128;
    let (mut width, mut span) = (1usize, base);
    while span <= count as u128 {
        width += 1;
        span *= base;
    }
    (1..=count as u128)
        .map(|i| {
            // (Strictly increasing, and never 0, since span > count)
            let mut v = i * span / (count as u128 + 1);
            let mut digits = vec![0usize; width];
            for d in digits.iter_mut().rev() {
                *d = (v % base) as usize;
                v /= base;
            }
            let key: String = digits.into_iter().map(digit).collect();
            key.trim_end_matches('0').to_string()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid(key: &str) -> bool {
        !key.is_empty() && !key.ends_with('0') && key.bytes().all(|c| DIGITS.contains(&c))
    }

    /// A key of any length has a key after it, and between it and the next: found by a loop, never a call a digit.
    #[test]
    fn a_key_of_any_length_has_a_next() {
        let long = "z".repeat(200_000);
        let after = key_between(Some(&long), None);
        assert!(after.as_str() > long.as_str() && after.len() <= long.len() + 1);
        let upper = format!("{long}z");
        let between = key_between(Some(&long), Some(&upper));
        assert!(between.as_str() > long.as_str() && between < upper);
        let before = key_between(None, Some(&"0".repeat(200_000)));
        assert!(!before.is_empty());
    }

    #[test]
    fn the_first_key_is_the_middle() {
        assert_eq!(key_between(None, None), "V");
        assert!(key_between(None, Some("V")).as_str() < "V");
        assert!(key_between(Some("V"), None).as_str() > "V");
    }

    #[test]
    fn keys_go_strictly_between_neighbours() {
        let cases = [
            (None, Some("1")),
            (None, Some("01")),
            (Some("1"), Some("2")),
            (Some("1"), Some("12")),
            (Some("1"), Some("102")),
            (Some("y"), Some("z")),
            (Some("z"), None),
            (Some("zzzz"), None),
            (Some("V"), Some("V1")),
            (Some("a0001"), Some("a0002")),
        ];
        for (a, b) in cases {
            let key = key_between(a, b);
            assert!(valid(&key), "{a:?} {b:?} -> {key}");
            assert!(a.is_none_or(|a| a < key.as_str()), "{a:?} {b:?} -> {key}");
            assert!(b.is_none_or(|b| key.as_str() < b), "{a:?} {b:?} -> {key}");
        }
    }

    #[test]
    fn inserting_again_and_again_at_one_place_stays_in_order() {
        // Always between the first two, always at the end, always at the start, and in a seeded random place.
        let mut keys = vec![key_between(None, None)];
        for _ in 0..200 {
            let k = key_between(Some(&keys[0]), keys.get(1).map(String::as_str));
            keys.insert(1, k);
            let end = key_between(keys.last().map(String::as_str), None);
            keys.push(end);
            let start = key_between(None, Some(&keys[0]));
            keys.insert(0, start);
        }
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..2000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let at = (seed as usize) % (keys.len() + 1);
            let a = at.checked_sub(1).map(|i| keys[i].as_str());
            let b = keys.get(at).map(String::as_str);
            let k = key_between(a, b);
            keys.insert(at, k);
        }
        assert!(keys.iter().all(|k| valid(k)));
        assert!(keys.windows(2).all(|w| w[0] < w[1]), "keys out of order");
        // Repeated inserts at one place grow keys slowly, not by a digit each time.
        assert!(
            keys.iter().all(|k| k.len() < 60),
            "{:?}",
            keys.iter().map(String::len).max()
        );
    }

    #[test]
    fn keys_out_of_order_still_give_a_key_after_the_first() {
        assert!(key_between(Some("V"), Some("V")).as_str() > "V");
        assert!(key_between(Some("b"), Some("a")).as_str() > "b");
    }

    /// A long list made at once (this project's pages, imported) gets short keys with room between each two, rather
    /// than keys a digit longer every few items.
    #[test]
    fn a_long_list_made_at_once_keeps_its_keys_short() {
        for count in [1, 61, 62, 109, 5000] {
            let keys = keys_in_order(count);
            assert_eq!(keys.len(), count);
            assert!(keys.windows(2).all(|w| w[0] < w[1]), "{count}: in order");
            assert!(keys.iter().all(|k| valid(k)), "{count}: valid");
            assert!(keys.iter().all(|k| k.len() <= 3), "{count}: short, the longest {:?}", keys.iter().map(String::len).max());
            assert!(keys.windows(2).all(|w| key_between(Some(&w[0]), Some(&w[1])) > w[0]), "{count}: room between");
        }
    }

    #[test]
    fn a_list_made_at_once_is_in_order() {
        let keys = keys_in_order(500);
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        assert!(keys.iter().all(|k| valid(k)));
    }
}
