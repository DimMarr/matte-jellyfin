//! Finds Jellyfin servers on the local network: the server answers a UDP
//! broadcast on port 7359 with a small JSON description of itself.

use std::collections::HashSet;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use serde::Deserialize;

const PROBE: &[u8] = b"Who is JellyfinServer?";
const PORT: u16 = 7359;
/// Replies are untrusted LAN input: keep at most this many servers.
const MAX_FOUND: usize = 32;

/// A server that answered the broadcast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Reply {
    address: String,
    id: String,
    name: String,
}

/// Reads a server's answer; `None` if it is not one, or its address is not
/// http(s).
pub fn parse(reply: &[u8]) -> Option<Found> {
    let r: Reply = serde_json::from_slice(reply).ok()?;
    if r.address.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let url = r.address.trim_end_matches('/').to_string();
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://"))?;
    let id_ok = r.id.len() == 32 && r.id.bytes().all(|b| b.is_ascii_hexdigit());
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || !id_ok {
        return None;
    }
    Some(Found { id: r.id.to_ascii_lowercase(), name: r.name, url })
}

/// Broadcasts on the local network and collects the answers for `wait`.
/// An I/O error is logged and gives no server. Blocks for `wait`: run it off
/// the UI thread.
#[allow(dead_code)]
pub fn search(wait: Duration) -> Vec<Found> {
    let to = SocketAddr::from(([255, 255, 255, 255], PORT));
    search_at(to, wait).unwrap_or_else(|e| {
        eprintln!("jellyfin: discovery: {e}");
        Vec::new()
    })
}

/// Sends the probe to `to` (at 0 and at `wait / 2`) and reads answers until
/// `wait` has passed, one server per id.
pub fn search_at(to: SocketAddr, wait: Duration) -> std::io::Result<Vec<Found>> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.set_broadcast(true)?;
    let start = Instant::now();
    let end = start + wait;
    let resend = start + wait / 2;
    let mut sent_again = false;
    socket.send_to(PROBE, to)?;
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let mut buf = [0u8; 2048];
    loop {
        let now = Instant::now();
        if now >= end {
            break;
        }
        if !sent_again && now >= resend {
            sent_again = true;
            // The first probe went out: a failed resend is not fatal.
            let _ = socket.send_to(PROBE, to);
        }
        let next = if sent_again { end } else { resend.min(end) };
        let slice = next.saturating_duration_since(now).max(Duration::from_millis(1));
        socket.set_read_timeout(Some(slice))?;
        match socket.recv_from(&mut buf) {
            Ok((n, _)) => {
                if let Some(f) = parse(&buf[..n]) {
                    if seen.insert(f.id.clone()) {
                        found.push(f);
                        if found.len() >= MAX_FOUND {
                            break;
                        }
                    }
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) if found.is_empty() => return Err(e),
            Err(_) => break,
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    fn reply() -> String {
        format!(r#"{{"Address":"http://192.168.1.20:8096","Id":"{ID}","Name":"Den","EndpointAddress":null}}"#)
    }

    #[test]
    fn parses_a_reply() {
        let f = parse(reply().as_bytes()).unwrap();
        assert_eq!(f.url, "http://192.168.1.20:8096");
        assert_eq!(f.name, "Den");
        assert_eq!(f.id, ID);
        let slash = reply().replace("8096", "8096/");
        assert_eq!(parse(slash.as_bytes()).unwrap().url, f.url);
    }

    #[test]
    fn ignores_bad_replies() {
        let ftp = format!(r#"{{"Address":"ftp://a","Id":"{ID}","Name":"A"}}"#);
        let with = |addr: &str, id: &str| format!(r#"{{"Address":"{addr}","Id":"{id}","Name":"A"}}"#);
        let others = [
            with("http://a", &ID[..31]),
            with("http://a", &"g".repeat(32)),
            with("http://", ID),
            with("http://a b", ID),
            with("http://u@h", ID),
        ];
        for bad in [&b"nope"[..], br#"{"Id":"x"}"#, ftp.as_bytes(), b"Who is JellyfinServer?"] {
            assert_eq!(parse(bad), None);
        }
        for bad in &others {
            assert_eq!(parse(bad.as_bytes()), None, "{bad}");
        }
        let upper = with("http://a", &ID.to_uppercase());
        assert_eq!(parse(upper.as_bytes()).unwrap().id, ID);
    }

    #[test]
    fn finds_a_server_on_loopback() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let to = server.local_addr().unwrap();
        server.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let body = reply();
        let t = std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            for _ in 0..2 {
                let Ok((n, from)) = server.recv_from(&mut buf) else {
                    return;
                };
                assert_eq!(&buf[..n], PROBE);
                server.send_to(body.as_bytes(), from).unwrap();
                server.send_to(body.as_bytes(), from).unwrap();
            }
        });
        let found = search_at(to, Duration::from_millis(300)).unwrap();
        t.join().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Den");
    }
}
