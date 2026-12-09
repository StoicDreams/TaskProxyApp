//! Item ids: random, so two people making items on two branches never pick the same one (no counter to clash).

/// Crockford's base 32 in lowercase: digits and letters without `i`, `l`, `o` and `u`, easy to read and type.
const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// How many characters an id has: 10 base-32 characters are 50 random bits.
pub const ID_LEN: usize = 10;

/// A new random id, such as `k3j9x2abqe`.
pub fn new_id() -> String {
    let mut bytes = [0u8; ID_LEN];
    getrandom::fill(&mut bytes).expect("the system's random numbers");
    bytes.iter().map(|b| ALPHABET[(b % 32) as usize] as char).collect()
}

/// Whether `id` can be part of a file name: letters, digits, `-` and `_`, as an agent might write one by hand too.
pub fn is_valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_fit_a_file_name() {
        let ids: HashSet<String> = (0..10_000).map(|_| new_id()).collect();
        assert_eq!(ids.len(), 10_000);
        assert!(ids.iter().all(|id| id.len() == ID_LEN && is_valid_id(id)));
    }

    #[test]
    fn only_file_name_safe_ids_are_valid() {
        assert!(is_valid_id("ab_3-x"));
        assert!(!is_valid_id(""));
        assert!(!is_valid_id("../x"));
        assert!(!is_valid_id("a b"));
    }
}
