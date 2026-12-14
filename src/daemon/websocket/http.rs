use std::io::Read;
use std::net::SocketAddr;

const MAX_HEADERS: usize = 64;

pub(super) struct Parsed {
    pub(super) method: String,
    headers: Vec<(String, String)>,
}

impl Parsed {
    pub(super) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

pub(super) fn parse_head(head: &[u8]) -> Result<Parsed, u16> {
    let text = std::str::from_utf8(head).map_err(|_| 400u16)?;
    let mut lines = text.split("\r\n");
    let line = lines.next().ok_or(400u16)?;
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(400);
    };
    if !matches!(version, "HTTP/1.0" | "HTTP/1.1") || !target.starts_with('/') {
        return Err(400);
    }
    let mut headers = Vec::new();
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(400u16)?;
        if name.is_empty() || name.bytes().any(|byte| byte <= b' ' || byte >= 0x7f) {
            return Err(400);
        }
        let name = name.to_ascii_lowercase();
        if name == "host" && headers.iter().any(|(key, _)| key == "host") {
            return Err(400);
        }
        headers.push((name, value.trim().to_owned()));
        if headers.len() > MAX_HEADERS {
            return Err(431);
        }
    }
    Ok(Parsed {
        method: method.into(),
        headers,
    })
}

pub(super) fn host_allowed(host: &str, arrived: SocketAddr) -> bool {
    let port = arrived.port();
    host == arrived.to_string()
        || (arrived.ip().is_loopback() && host == format!("localhost:{port}"))
}

pub(super) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |difference, (x, y)| difference | (x ^ y))
            == 0
}

pub(super) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let byte = |i| u32::from(chunk.get(i).copied().unwrap_or(0));
        let n = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        for index in 0..4 {
            let ch = (index <= chunk.len())
                .then(|| {
                    ALPHABET
                        .get(((n >> (18 - 6 * index)) & 63) as usize)
                        .copied()
                })
                .flatten()
                .unwrap_or(b'=');
            text.push(char::from(ch));
        }
    }
    text
}

pub(super) fn random_token() -> Result<String, crate::Error> {
    let mut bytes = [0u8; 32];
    #[cfg(unix)]
    let read =
        std::fs::File::open("/dev/urandom").and_then(|mut source| source.read_exact(&mut bytes));
    #[cfg(windows)]
    let read = langspan_windows::fill_random(&mut bytes);
    read.map_err(|error| format!("cannot read randomness for the access token: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc_4648_vectors() {
        for (input, output) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), output);
        }
    }

    #[test]
    fn only_the_arrival_address_is_an_acceptable_host() {
        let loopback: SocketAddr = "127.0.0.1:7311".parse().unwrap();
        assert!(host_allowed("127.0.0.1:7311", loopback));
        assert!(host_allowed("localhost:7311", loopback));
        assert!(!host_allowed("localhost", loopback));
        assert!(!host_allowed("evil.example:7311", loopback));
        assert!(!host_allowed("127.0.0.1:7312", loopback));
        let v6: SocketAddr = "[::1]:7311".parse().unwrap();
        assert!(host_allowed("[::1]:7311", v6));
        let lan: SocketAddr = "192.168.1.5:7311".parse().unwrap();
        assert!(host_allowed("192.168.1.5:7311", lan));
        assert!(!host_allowed("localhost:7311", lan));
    }
}
