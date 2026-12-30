//! Join socket inodes from the target's fd table to its network namespace.
//! Never resolve addresses, inspect file contents or open network sockets.
use std::{
    collections::HashSet,
    fs,
    io::{self, BufRead, BufReader, Read},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::Path,
};

const MAX_FDS: usize = 4096;
const MAX_ROWS: usize = 1024;
const MAX_TABLE_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Entries {
    pub rows: Vec<[String; 4]>,
    pub partial: bool,
}

fn endpoint(input: &str) -> Option<SocketAddr> {
    let (hex, port) = input.split_once(':')?;
    // procfs prints each 32-bit word in host byte order, even for IPv6.
    let word = |s| u32::from_str_radix(s, 16).ok().map(u32::to_ne_bytes);
    let ip = match hex.len() {
        8 => IpAddr::V4(Ipv4Addr::from(word(hex)?)),
        32 if hex.is_ascii() => {
            let mut addr = [0; 16];
            for (i, chunk) in addr.chunks_exact_mut(4).enumerate() {
                chunk.copy_from_slice(&word(&hex[i * 8..i * 8 + 8])?);
            }
            IpAddr::V6(Ipv6Addr::from(addr))
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, u16::from_str_radix(port, 16).ok()?))
}

fn connection(line: &str, protocol: &str, owned: &HashSet<u64>) -> Option<[String; 4]> {
    let mut fields = line.split_ascii_whitespace();
    let local = fields.nth(1)?;
    let remote = fields.next()?;
    let state = match fields.next()? {
        "01" if protocol == "UDP" => "Connected",
        "01" => "Established",
        "02" | "03" => "Connecting",
        "04" | "05" | "08" | "09" | "0B" => "Closing",
        _ => return None,
    };
    let inode = fields.nth(5)?.parse::<u64>().ok()?;
    if !owned.contains(&inode) {
        return None;
    }
    Some([
        protocol.into(),
        endpoint(local)?.to_string(),
        endpoint(remote)?.to_string(),
        state.into(),
    ])
}

pub(super) fn read(root: &Path, network: bool) -> io::Result<Entries> {
    let mut entries = Entries::default();
    let mut sockets = HashSet::new();
    for (i, entry) in fs::read_dir(root.join("fd"))?.enumerate() {
        if i >= MAX_FDS || entries.rows.len() >= MAX_ROWS {
            entries.partial = true;
            break;
        }
        let entry = entry?;
        let path = match fs::read_link(entry.path()) {
            Ok(path) => path,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => {
                entries.partial = true;
                continue;
            }
        };
        let text = path.to_string_lossy();
        if network {
            if let Some(inode) = text
                .strip_prefix("socket:[")
                .and_then(|v| v.strip_suffix(']'))
                .and_then(|s| s.parse::<u64>().ok())
            {
                sockets.insert(inode);
            }
        } else if path.is_absolute() {
            entries.rows.push([
                entry.file_name().to_string_lossy().into_owned(),
                text.replace(char::is_control, " "),
                String::new(),
                String::new(),
            ]);
        }
    }
    if sockets.is_empty() {
        entries
            .rows
            .sort_unstable_by_key(|r| r[0].parse::<u32>().unwrap_or_default());
        return Ok(entries);
    }
    for (table, protocol) in [
        ("tcp", "TCP"),
        ("tcp6", "TCP"),
        ("udp", "UDP"),
        ("udp6", "UDP"),
    ] {
        let file = match fs::File::open(root.join("net").join(table)) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => {
                entries.partial = true;
                continue;
            }
        };
        let mut reader = BufReader::new(file.take(MAX_TABLE_BYTES));
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 {
                break;
            }
            if !line.ends_with('\n') {
                entries.partial = true;
                break;
            }
            if let Some(row) = connection(&line, protocol, &sockets) {
                entries.rows.push(row);
                if entries.rows.len() >= MAX_ROWS {
                    entries.partial = true;
                    return Ok(entries);
                }
            }
        }
        entries.partial |= reader.get_ref().limit() == 0;
    }
    entries.rows.sort_unstable();
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_connected_owned_sockets() {
        let owned = HashSet::from([123]);
        let line = "1: 0100007F:01BB 0100007F:CAFE 01 0:0 00:0 0 1000 0 123 0";
        let result = connection(line, "TCP", &owned).unwrap();
        #[cfg(target_endian = "little")]
        assert_eq!(
            result,
            ["TCP", "127.0.0.1:443", "127.0.0.1:51966", "Established"]
        );
        assert!(connection(line, "UDP", &HashSet::from([321])).is_none());
        for state in ["0A", "07", "06"] {
            assert!(
                connection(&line.replace(" 01 ", &format!(" {state} ")), "TCP", &owned).is_none()
            );
        }
        #[cfg(target_endian = "little")]
        assert_eq!(
            endpoint("00000000000000000000000001000000:0050")
                .unwrap()
                .to_string(),
            "[::1]:80"
        );
        assert!(endpoint("bogus:80").is_none());
    }
}
