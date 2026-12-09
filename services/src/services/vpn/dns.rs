//! DNS for private names, asked of the VPN's own DNS server inside the tunnel: a query for a name's IPv4 addresses
//! (A), and its answer read.

use std::net::Ipv4Addr;

/// A query for `name`'s A records, with id `id`, recursion desired.
pub fn query(id: u16, name: &str) -> Result<Vec<u8>, String> {
    let mut out = id.to_be_bytes().to_vec();
    out.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(format!("{name} isn't a host name."));
        }
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out.extend_from_slice(&[0, 1, 0, 1]);
    Ok(out)
}

/// Skips a name (labels or a pointer) at `at`.
fn skip_name(bytes: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let len = *bytes.get(at)?;
        if len & 0xc0 == 0xc0 {
            return Some(at + 2);
        }
        if len == 0 {
            return Some(at + 1);
        }
        at += 1 + len as usize;
    }
}

/// An answer to query `id`: its IPv4 addresses, or why there are none.
pub fn answer(bytes: &[u8], id: u16) -> Result<Vec<Ipv4Addr>, String> {
    if bytes.len() < 12 || u16::from_be_bytes([bytes[0], bytes[1]]) != id {
        return Err(String::from("Not this query's answer."));
    }
    let code = bytes[3] & 0x0f;
    if code == 3 {
        return Err(String::from("The VPN's DNS server doesn't know that name."));
    }
    if code != 0 {
        return Err(format!("The VPN's DNS server couldn't answer (code {code})."));
    }
    let questions = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    let answers = u16::from_be_bytes([bytes[6], bytes[7]]) as usize;
    let mut at = 12;
    for _ in 0..questions {
        at = skip_name(bytes, at).ok_or("A short answer.")? + 4;
    }
    let mut found = Vec::new();
    for _ in 0..answers {
        at = skip_name(bytes, at).ok_or("A short answer.")?;
        let head = bytes.get(at..at + 10).ok_or("A short answer.")?;
        let kind = u16::from_be_bytes([head[0], head[1]]);
        let len = u16::from_be_bytes([head[8], head[9]]) as usize;
        let data = bytes.get(at + 10..at + 10 + len).ok_or("A short answer.")?;
        if kind == 1 && len == 4 {
            found.push(Ipv4Addr::new(data[0], data[1], data[2], data[3]));
        }
        at += 10 + len;
    }
    if found.is_empty() {
        return Err(String::from("The VPN's DNS server has no IPv4 address for that name."));
    }
    Ok(found)
}

/// The name a query asks for (for the tests' server).
#[cfg(test)]
pub fn name_of(query: &[u8]) -> String {
    let mut at = 12;
    let mut labels = Vec::new();
    while let Some(len) = query.get(at).copied().filter(|l| *l > 0) {
        labels.push(String::from_utf8_lossy(query.get(at + 1..at + 1 + len as usize).unwrap_or_default()).into_owned());
        at += 1 + len as usize;
    }
    labels.join(".")
}

/// An answer to `query` with `addresses` (for the tests' server).
#[cfg(test)]
pub fn reply(query: &[u8], addresses: &[Ipv4Addr]) -> Vec<u8> {
    let mut out = query.to_vec();
    out[2] = 0x81;
    out[3] = if addresses.is_empty() { 0x83 } else { 0x80 };
    out[6..8].copy_from_slice(&(addresses.len() as u16).to_be_bytes());
    for a in addresses {
        out.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
        out.extend_from_slice(&a.octets());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_is_written_and_its_answer_read() {
        let q = query(0x1234, "db.corp.example").unwrap();
        assert_eq!(&q[..4], &[0x12, 0x34, 1, 0]);
        assert!(q.windows(4).any(|w| w == b"\x02db\x04"));
        let addresses = [Ipv4Addr::new(10, 0, 3, 4), Ipv4Addr::new(10, 0, 3, 5)];
        assert_eq!(answer(&reply(&q, &addresses), 0x1234).unwrap(), addresses);
        assert!(answer(&reply(&q, &[]), 0x1234).unwrap_err().contains("doesn't know"));
        assert!(answer(&reply(&q, &addresses), 0x9999).is_err());
        assert!(query(1, "a..b").is_err());
        assert_eq!(name_of(&q), "db.corp.example");
    }
}
