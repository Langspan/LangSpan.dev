//! Named-host matching, reusable owner-only token files and static home-screen
//! assets for `langspan dashboard` behind a private VPN proxy (issue #993).

use std::{
    fmt, fs,
    net::{Ipv6Addr, SocketAddr},
    path::Path,
};

/// A 64-character hex token plus optional CRLF fits well inside this bound.
const MAX_TOKEN_FILE_BYTES: u64 = 256;

/// Brand icons from the approved kit, embedded byte-for-byte.
const ICON_SVG: &[u8] = include_bytes!("../../docs/assets/brand/langspan-icon-light.svg");
const ICON_PNG: &[u8] = include_bytes!("../../docs/assets/brand/langspan-avatar.png");

/// Installable web app manifest: fixed metadata and static icon paths only,
/// never a token or any runtime value.
const MANIFEST: &str = r##"{
  "name": "LangSpan Live",
  "short_name": "LangSpan",
  "start_url": "/",
  "scope": "/",
  "display": "standalone",
  "background_color": "#f4f3ef",
  "theme_color": "#f4f3ef",
  "icons": [
    {
      "src": "/icon-512.png",
      "sizes": "512x512",
      "type": "image/png",
      "purpose": "any"
    },
    {
      "src": "/icon-512.png",
      "sizes": "512x512",
      "type": "image/png",
      "purpose": "maskable"
    },
    {
      "src": "/icon.svg",
      "sizes": "any",
      "type": "image/svg+xml",
      "purpose": "any"
    }
  ]
}
"##;

#[derive(Clone, Debug, PartialEq, Eq)]
enum HostKind {
    Name(String),
    Ipv6(Ipv6Addr),
}

/// An explicitly allowed `Host` header value (`hostname`, `hostname:port`,
/// IPv4 with optional port, or bracketed IPv6 with optional port).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AllowedHost {
    host: HostKind,
    port: Option<u16>,
}

impl fmt::Display for AllowedHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.host, self.port) {
            (HostKind::Name(name), None) => write!(f, "{name}"),
            (HostKind::Name(name), Some(port)) => write!(f, "{name}:{port}"),
            (HostKind::Ipv6(addr), None) => write!(f, "[{addr}]"),
            (HostKind::Ipv6(addr), Some(port)) => write!(f, "[{addr}]:{port}"),
        }
    }
}

impl AllowedHost {
    pub(super) fn parse(raw: &str) -> Result<Self, crate::Error> {
        if raw.is_empty() {
            return Err("--allow-host must not be empty".into());
        }
        if raw.contains("://") {
            return Err(format!(
                "--allow-host {raw:?} must be a host name or host:port without http:// or https://"
            )
            .into());
        }
        if raw.bytes().any(|b| b <= b' ' || b >= 0x7f) {
            return Err(format!(
                "--allow-host {raw:?} must not contain whitespace or control characters"
            )
            .into());
        }
        if let Some(rest) = raw.strip_prefix('[') {
            let (addr_str, after) = rest.split_once(']').ok_or_else(|| {
                format!(
                    "--allow-host {raw:?} has an unclosed IPv6 bracket; use [ADDR] or [ADDR]:PORT"
                )
            })?;
            let addr: Ipv6Addr = addr_str.parse().map_err(|_| {
                format!("--allow-host {raw:?} is not a valid bracketed IPv6 address")
            })?;
            let port = parse_optional_port(after, raw)?;
            return Ok(Self {
                host: HostKind::Ipv6(addr),
                port,
            });
        }
        let (host_str, port) = match raw.split_once(':') {
            Some((host_part, port_part)) => {
                if port_part.contains(':') {
                    return Err(format!(
                        "--allow-host {raw:?} has multiple colons; bracket IPv6 addresses as [ADDR] or [ADDR]:PORT"
                    )
                    .into());
                }
                (host_part, Some(parse_port(port_part, raw)?))
            }
            None => (raw, None),
        };
        if !valid_hostname(host_str) {
            return Err(format!(
                "--allow-host {raw:?} must be a hostname or IP address with an optional :PORT, such as mac.tailnet.ts.net"
            )
            .into());
        }
        Ok(Self {
            host: HostKind::Name(host_str.to_ascii_lowercase()),
            port,
        })
    }

    pub(super) fn matches(&self, host_header: &str) -> bool {
        Self::parse(host_header).is_ok_and(|incoming| incoming == *self)
    }
}

fn parse_optional_port(after: &str, raw: &str) -> Result<Option<u16>, crate::Error> {
    if after.is_empty() {
        return Ok(None);
    }
    let port_str = after.strip_prefix(':').ok_or_else(|| {
        format!("--allow-host {raw:?} has unexpected characters after the closing IPv6 bracket")
    })?;
    Ok(Some(parse_port(port_str, raw)?))
}

fn parse_port(port_str: &str, raw: &str) -> Result<u16, crate::Error> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(
            format!("--allow-host {raw:?} must have a numeric port between 1 and 65535").into(),
        );
    }
    let port: u16 = port_str
        .parse::<u16>()
        .ok()
        .filter(|port| *port > 0 && port.to_string() == port_str)
        .ok_or_else(|| format!("--allow-host {raw:?} must have a port between 1 and 65535"))?;
    Ok(port)
}

fn valid_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    host.split('.').all(|label| {
        let bytes = label.as_bytes();
        let Some(first) = bytes.first() else {
            return false;
        };
        let Some(last) = bytes.last() else {
            return false;
        };
        bytes.len() <= 63
            && first.is_ascii_alphanumeric()
            && last.is_ascii_alphanumeric()
            && bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
    })
}

pub(super) fn parse_allowed_hosts(raw: &[String]) -> Result<Vec<AllowedHost>, crate::Error> {
    raw.iter().map(|entry| AllowedHost::parse(entry)).collect()
}

/// Whether `host` is acceptable for a connection arriving on `arrived`,
/// either matching the arrival address or an explicitly allowed proxy host.
pub(super) fn host_permitted(host: &str, arrived: SocketAddr, allowed: &[AllowedHost]) -> bool {
    super::host_allowed(host, arrived) || allowed.iter().any(|entry| entry.matches(host))
}

/// Static home-screen manifest and brand icons served without an access token
/// so browsers can install the shortcut without placing the token in any URL.
pub(super) fn static_asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    match path {
        "/manifest.webmanifest" => Some((
            "application/manifest+json; charset=utf-8",
            MANIFEST.as_bytes(),
        )),
        "/icon.svg" => Some(("image/svg+xml; charset=utf-8", ICON_SVG)),
        "/icon-512.png" | "/apple-touch-icon.png" => Some(("image/png", ICON_PNG)),
        _ => None,
    }
}

/// Reads an existing owner-only 256-bit hex token from `path`, or atomically
/// creates a new owner-only (`0600`) file with a fresh token when missing.
/// Refuses symlinks, non-regular files, group/world-accessible files and
/// malformed token contents.
pub(super) fn load_or_create_token(path: &Path) -> Result<String, crate::Error> {
    if path.as_os_str().is_empty() {
        return Err("--token-file must not be empty".into());
    }
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "--token-file {} must be a regular file, not a symbolic link",
                    path.display()
                )
                .into());
            }
            if !meta.is_file() {
                return Err(
                    format!("--token-file {} must be a regular file", path.display()).into(),
                );
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!("cannot inspect --token-file {}: {error}", path.display()).into());
        }
    }
    match crate::fs::local::read_private(path, MAX_TOKEN_FILE_BYTES)? {
        Some(bytes) => parse_token_bytes(&bytes, path),
        None => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
                && !parent.exists()
            {
                crate::fs::local::private_directories(parent).map_err(|error| {
                    format!(
                        "cannot create parent directory {} for --token-file: {error}",
                        parent.display()
                    )
                })?;
            }
            let token = super::random_token()?;
            crate::fs::local::replace_file(path, format!("{token}\n").as_bytes(), true).map_err(
                |error| format!("cannot write --token-file {}: {error}", path.display()),
            )?;
            Ok(token)
        }
    }
}

fn parse_token_bytes(bytes: &[u8], path: &Path) -> Result<String, crate::Error> {
    let text = std::str::from_utf8(bytes).map_err(|_| {
        format!(
            "--token-file {} must be UTF-8 holding a 64-character hexadecimal token (remove it to generate a new one)",
            path.display()
        )
    })?;
    let trimmed = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text);
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(trimmed.to_owned())
    } else {
        Err(format!(
            "--token-file {} must hold a single 64-character hexadecimal token with no spaces or extra lines (remove it to generate a new one)",
            path.display()
        )
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_host_matches_exact_host_case_insensitively_and_rejects_bad_values() {
        let plain = AllowedHost::parse("Mac.Tailnet.TS.Net").unwrap();
        assert_eq!(plain.to_string(), "mac.tailnet.ts.net");
        assert!(plain.matches("mac.tailnet.ts.net"));
        assert!(plain.matches("MAC.TAILNET.TS.NET"));
        assert!(!plain.matches("mac.tailnet.ts.net:443"));
        assert!(!plain.matches("mac.tailnet.ts.net:8443"));
        assert!(!plain.matches("evil.example"));
        assert!(!plain.matches("mac.tailnet.ts.net/path"));

        let with_port = AllowedHost::parse("mac.tailnet.ts.net:8443").unwrap();
        assert!(with_port.matches("mac.tailnet.ts.net:8443"));
        assert!(with_port.matches("MAC.tailnet.ts.net:8443"));
        assert!(!with_port.matches("mac.tailnet.ts.net"));
        assert!(!with_port.matches("mac.tailnet.ts.net:7311"));

        let short_name = AllowedHost::parse("macbook").unwrap();
        assert!(short_name.matches("MACBOOK"));

        let v4 = AllowedHost::parse("100.64.0.9:7311").unwrap();
        assert!(v4.matches("100.64.0.9:7311"));
        assert!(!v4.matches("100.64.0.9"));

        let v6 = AllowedHost::parse("[FD7A:0:0::1]:8443").unwrap();
        assert!(v6.matches("[fd7a::1]:8443"));
        assert!(!v6.matches("[fd7a::1]"));
        assert!(!v6.matches("[fd7a::2]:8443"));

        for bad in [
            "",
            " ",
            "https://mac.tailnet.ts.net",
            "http://mac.tailnet.ts.net",
            "mac.tailnet.ts.net/foo",
            "*.tailnet.ts.net",
            ".tailnet.ts.net",
            "mac.tailnet.ts.net.",
            "mac..ts.net",
            "-mac.ts.net",
            "mac-.ts.net",
            "user@mac.ts.net",
            "mac.ts.net:0",
            "mac.ts.net:080",
            "mac.ts.net:65536",
            "mac.ts.net:abc",
            "mac.ts.net:",
            "mac.ts.net:80:80",
            "fd7a::1",
            "[fd7a::1",
            "[not-ipv6]",
            "[fd7a::1]extra",
            "mac.ts.net\nevil.example",
        ] {
            assert!(AllowedHost::parse(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn host_permitted_keeps_loopback_and_adds_explicit_proxy_hosts() {
        let loopback: SocketAddr = "127.0.0.1:7311".parse().unwrap();
        let allowed = parse_allowed_hosts(&["mac.tailnet.ts.net".into()]).unwrap();
        assert!(host_permitted("127.0.0.1:7311", loopback, &allowed));
        assert!(host_permitted("localhost:7311", loopback, &allowed));
        assert!(host_permitted("mac.tailnet.ts.net", loopback, &allowed));
        assert!(host_permitted("MAC.TAILNET.TS.NET", loopback, &allowed));
        assert!(!host_permitted("evil.example", loopback, &allowed));
        assert!(!host_permitted(
            "mac.tailnet.ts.net:7311",
            loopback,
            &allowed
        ));
    }

    #[test]
    fn static_assets_are_valid_brand_resources_with_no_token_placeholder() {
        let (mime, body) = static_asset("/manifest.webmanifest").unwrap();
        assert!(mime.starts_with("application/manifest+json"));
        let manifest: serde_json::Value = serde_json::from_slice(body).unwrap();
        assert_eq!(manifest["name"], "LangSpan Live");
        assert_eq!(manifest["start_url"], "/");
        assert_eq!(manifest["display"], "standalone");
        assert!(!String::from_utf8_lossy(body).contains("?t="));

        let (svg_mime, svg) = static_asset("/icon.svg").unwrap();
        assert!(svg_mime.starts_with("image/svg+xml"));
        assert!(std::str::from_utf8(svg).unwrap().starts_with("<svg "));

        for png_path in ["/icon-512.png", "/apple-touch-icon.png"] {
            let (png_mime, png) = static_asset(png_path).unwrap();
            assert_eq!(png_mime, "image/png");
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        }
        assert!(static_asset("/other").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn token_file_creates_private_reuses_and_rejects_unsafe_or_malformed_files() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir =
            std::env::temp_dir().join(format!("langspan-token-file-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Creates a new 0600 file and reuses the exact same token on reload.
        let token_path = dir.join("nested/dashboard.token");
        let created = load_or_create_token(&token_path).unwrap();
        assert_eq!(created.len(), 64);
        assert!(created.bytes().all(|b| b.is_ascii_hexdigit()));
        let mode = fs::symlink_metadata(&token_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        let parent_mode = fs::symlink_metadata(dir.join("nested"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(parent_mode, 0o700);
        let reused = load_or_create_token(&token_path).unwrap();
        assert_eq!(reused, created);

        // Rejects group/world-readable file (0644).
        let wide = dir.join("wide.token");
        fs::write(&wide, format!("{created}\n")).unwrap();
        fs::set_permissions(&wide, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load_or_create_token(&wide).is_err());

        // Rejects symlink to a valid token file.
        let link = dir.join("link.token");
        symlink(&token_path, &link).unwrap();
        let err = load_or_create_token(&link).unwrap_err().to_string();
        assert!(err.contains("symbolic link"), "{err}");

        // Rejects dangling symlink without creating its target.
        let dangling_target = dir.join("never-created.token");
        let dangling = dir.join("dangling.token");
        symlink(&dangling_target, &dangling).unwrap();
        assert!(load_or_create_token(&dangling).is_err());
        assert!(!dangling_target.exists());

        // Rejects directory.
        assert!(load_or_create_token(&dir).is_err());

        // Rejects empty, whitespace and malformed contents even at 0600.
        for bad in [
            "",
            "\n",
            "   \n",
            "short",
            &format!(" {created}\n"),
            &format!("{created}\nsecond-line\n"),
            &"g".repeat(64),
        ] {
            let bad_path = dir.join("bad.token");
            let _ = fs::remove_file(&bad_path);
            fs::write(&bad_path, bad).unwrap();
            fs::set_permissions(&bad_path, fs::Permissions::from_mode(0o600)).unwrap();
            assert!(load_or_create_token(&bad_path).is_err(), "accepted {bad:?}");
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
