//! The opt-in loopback WebSocket (ADR 0043, "Transport"; issue #653): the
//! socket's frames, ordering and resume rules for a browser or another tool
//! that cannot open a Unix socket. Off unless the owner sets `websocket` in
//! `config.json`. It listens on loopback only, and a handshake must name a
//! loopback `Host` of this listener, an `Origin` the owner listed (when it
//! sends one; every browser does) and a client token the owner issued.
//! Anything else is refused before a frame is read. It adds no command and
//! grants nothing the socket does not. RFC 6455 text frames only, each at
//! most one protocol frame.

pub(crate) mod tokens;

use super::connection::{Context, Incoming, Outgoing, Reader as Frames, Writer, hold};
use crate::dashboard::{Parsed, base64, host_allowed, parse_head};
use crate::protocol::MAX_FRAME_BYTES;
use serde::Deserialize;
use std::{io, net::SocketAddr, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream, tcp},
    time::{Instant, timeout},
};

/// The subprotocol a client offers, and the one the coordinator answers.
const SUBPROTOCOL: &str = "langspan.v1";
/// A client offers its token as a second subprotocol after this prefix:
/// a browser cannot set any other header on a WebSocket.
const TOKEN_PREFIX: &str = "langspan.token.";
/// The handshake's request line and headers.
const MAX_HEAD_BYTES: usize = 8 * 1024;
const MAX_ORIGINS: usize = 16;
const ACCEPT_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// `websocket` in `config.json`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    /// A loopback address, `127.0.0.1:PORT` or `[::1]:PORT`; port 0 picks one.
    address: SocketAddr,
    /// The exact `Origin` values a browser client may send, such as
    /// `http://localhost:5173`.
    #[serde(default)]
    origins: Vec<String>,
}

impl Settings {
    /// Refuses an address that is not loopback and origins past their bounds.
    pub(super) fn check(&self) -> Result<(), crate::Error> {
        if !self.address.ip().is_loopback() {
            return Err(format!(
                "websocket.address {} is not a loopback address; the WebSocket listens on 127.0.0.1 or [::1] only",
                self.address
            )
            .into());
        }
        if self.origins.len() > MAX_ORIGINS
            || self
                .origins
                .iter()
                .any(|o| o.is_empty() || o.len() > 256 || !o.contains("://"))
        {
            return Err(format!(
                "websocket.origins lists at most {MAX_ORIGINS} origins, each a scheme and host such as \"http://localhost:5173\""
            )
            .into());
        }
        Ok(())
    }
}

pub(super) struct BoundWebSocket {
    listener: TcpListener,
    settings: Settings,
}

impl BoundWebSocket {
    pub(super) fn serve(self, context: &Context) {
        tokio::spawn(accept_web(self.listener, self.settings, context.clone()));
    }
}

/// Binds the listener when the owner configured one, refusing a non-loopback
/// address before startup reports readiness.
pub(super) async fn bind(
    settings: Option<Settings>,
) -> Result<Option<BoundWebSocket>, crate::Error> {
    let Some(settings) = settings else {
        return Ok(None);
    };
    settings.check()?;
    let listener = TcpListener::bind(settings.address)
        .await
        .map_err(|e| format!("bind the WebSocket on {}: {e}", settings.address))?;
    let bound = listener.local_addr()?;
    crate::text::log_line::log_json(
        &serde_json::json!({"level":"info","event":"websocket_ready","address":bound.to_string()}),
    );
    Ok(Some(BoundWebSocket { listener, settings }))
}

/// Accepts WebSocket clients for ever. Each holds a held-connection slot
/// from before its handshake, so a flood of handshakes is bounded too.
async fn accept_web(listener: TcpListener, settings: Settings, context: Context) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            let retry_at = Instant::now() + Duration::from_millis(50);
            crate::process::bounded::wait_for_deadline_async(retry_at).await;
            continue;
        };
        context.activity.touch();
        let Ok(held) = context.held.clone().try_acquire_owned() else {
            drop(stream);
            continue;
        };
        let (settings, context) = (settings.clone(), context.clone());
        tokio::spawn(async move {
            if let Some(frames) = handshake(stream, &settings, &context).await {
                hold(frames, held, None, &context).await;
            }
            context.activity.touch();
        });
    }
}

/// Reads and checks the upgrade request and answers it: the connection's
/// frames when it is accepted.
async fn handshake(
    stream: TcpStream,
    settings: &Settings,
    context: &Context,
) -> Option<(Frames, Writer)> {
    let arrived = stream.local_addr().ok()?;
    let io_timeout = Duration::from_millis(context.config.io_timeout_ms);
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let checked = match timeout(io_timeout, read_head(&mut reader)).await {
        Ok(Ok(head)) => parse_head(&head)
            .map_err(|reply| (reply.status, "malformed request"))
            .and_then(|request| {
                let clients = tokens::Clients::read(&context.directory)
                    .map_err(|_| (500, "the client tokens could not be read"))?;
                check(&request, arrived, &settings.origins, &clients)
            }),
        Ok(Err(_)) => Err((400, "malformed request")),
        Err(_) => Err((408, "request not received in time")),
    };
    let answer = match &checked {
        Ok(accept) => format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Protocol: {SUBPROTOCOL}\r\n\r\n"
        ),
        Err((status, why)) => {
            refused(&mut std::io::stderr().lock(), *status, why);
            format!(
                "HTTP/1.1 {status} Refused\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{why}\n",
                why.len() + 1
            )
        }
    };
    let written = timeout(io_timeout, writer.write_all(answer.as_bytes())).await;
    (checked.is_ok() && matches!(written, Ok(Ok(()))))
        .then(|| (Frames::Web(Reader(reader)), Writer::Web(Sender(writer))))
}

/// The request line and headers up to the empty line, without it. Bytes
/// after it stay in `reader`: a client may send its first frame at once.
async fn read_head(reader: &mut BufReader<tcp::OwnedReadHalf>) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    loop {
        let mut line = Vec::new();
        let room = (MAX_HEAD_BYTES + 1).saturating_sub(head.len());
        (&mut *reader)
            .take(room as u64)
            .read_until(b'\n', &mut line)
            .await?;
        if !line.ends_with(b"\r\n") {
            return Err(invalid("malformed request"));
        }
        if line == b"\r\n" {
            head.truncate(head.len().saturating_sub(2));
            return Ok(head);
        }
        head.extend_from_slice(&line);
    }
}

/// The `Sec-WebSocket-Accept` value for an accepted request, or the status
/// and reason it is refused with. `Host` first, so a rebound name is
/// refused before anything else is read.
fn check(
    request: &Parsed,
    arrived: SocketAddr,
    origins: &[String],
    clients: &tokens::Clients,
) -> Result<String, (u16, &'static str)> {
    if request.method != "GET" {
        return Err((405, "a WebSocket opens with GET"));
    }
    if !request
        .header("host")
        .is_some_and(|host| host_allowed(host, arrived))
    {
        return Err((
            421,
            "the Host header does not name this coordinator's WebSocket address",
        ));
    }
    if let Some(origin) = request.header("origin")
        && !origins.iter().any(|allowed| allowed == origin)
    {
        return Err((403, "the Origin is not in websocket.origins in config.json"));
    }
    let has = |name: &str, token: &str| {
        request
            .header(name)
            .is_some_and(|v| v.split(',').any(|p| p.trim().eq_ignore_ascii_case(token)))
    };
    if !has("upgrade", "websocket") || !has("connection", "upgrade") {
        return Err((400, "expected a WebSocket upgrade"));
    }
    if request.header("sec-websocket-version") != Some("13") {
        return Err((426, "this coordinator speaks WebSocket version 13"));
    }
    let key = request
        .header("sec-websocket-key")
        .filter(|key| key.len() == 24 && key.ends_with("=="))
        .ok_or((400, "expected a Sec-WebSocket-Key of 16 bytes"))?;
    let offered: Vec<&str> = request
        .header("sec-websocket-protocol")
        .map(|value| value.split(',').map(str::trim).collect())
        .unwrap_or_default();
    if !offered.contains(&SUBPROTOCOL) {
        return Err((400, "offer the subprotocol langspan.v1"));
    }
    let token = offered
        .iter()
        .find_map(|offer| offer.strip_prefix(TOKEN_PREFIX))
        .ok_or((
            401,
            "offer a client token as the subprotocol langspan.token.TOKEN; `langspan websocket token NAME` issues one",
        ))?;
    if !clients.admits(token) {
        return Err((
            401,
            "the client token is not one the owner issued, or it was revoked; `langspan websocket token NAME` issues one",
        ));
    }
    Ok(accept_key(key))
}

fn accept_key(key: &str) -> String {
    base64(&crate::git::sha1::digest(&[
        key.as_bytes(),
        ACCEPT_GUID.as_bytes(),
    ]))
}

/// Reads a client's frames.
pub(super) struct Reader<R = tcp::OwnedReadHalf>(BufReader<R>);

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

impl<R: tokio::io::AsyncRead + Unpin> Reader<R> {
    /// The next text message or ping, skipping pongs.
    pub(super) async fn next(&mut self) -> io::Result<Incoming> {
        loop {
            let mut head = [0u8; 2];
            match self.0.read_exact(&mut head).await {
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(Incoming::Closed),
                read => read?,
            };
            let [first, second] = head;
            let (fin, opcode) = (first & 0x80 != 0, first & 0x0f);
            if first & 0x70 != 0 || second & 0x80 == 0 {
                return Err(invalid(
                    "a client's WebSocket frame must be masked, without extensions",
                ));
            }
            let length = match second & 0x7f {
                126 => u64::from(self.0.read_u16().await?),
                127 => self.0.read_u64().await?,
                length => u64::from(length),
            };
            if length > MAX_FRAME_BYTES as u64 || opcode >= 8 && (length > 125 || !fin) {
                return Err(invalid("a WebSocket message is at most 64 KiB"));
            }
            let mut mask = [0u8; 4];
            self.0.read_exact(&mut mask).await?;
            let mut payload = vec![0u8; usize::try_from(length).unwrap_or(0)];
            self.0.read_exact(&mut payload).await?;
            for (byte, key) in payload.iter_mut().zip(mask.iter().cycle()) {
                *byte ^= key;
            }
            match opcode {
                0x1 if fin => return Ok(Incoming::Text(payload)),
                0x8 => return Ok(Incoming::Closed),
                0x9 => return Ok(Incoming::Ping(payload)),
                0xa => {}
                _ => {
                    return Err(invalid(
                        "send each request as one unfragmented text message",
                    ));
                }
            }
        }
    }
}

/// Writes frames to a client, unmasked as RFC 6455 has a server write them.
pub(super) struct Sender(tcp::OwnedWriteHalf);

impl Sender {
    pub(super) async fn send(&mut self, frame: &Outgoing) -> io::Result<()> {
        let bytes = match frame {
            Outgoing::Text(line) => encode(0x1, line.strip_suffix(b"\n").unwrap_or(line)),
            Outgoing::Pong(payload) => encode(0xa, payload),
        };
        self.0.write_all(&bytes).await
    }

    /// A close frame with status 1000, the normal end.
    pub(super) async fn close(&mut self) {
        let _ = self.0.write_all(&encode(0x8, &1000u16.to_be_bytes())).await;
    }
}

fn encode(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = vec![0x80 | opcode];
    match payload.len() {
        length @ 0..=125 => frame.push(length as u8),
        length @ 126..=0xffff => {
            frame.push(126);
            frame.extend_from_slice(&(length as u16).to_be_bytes());
        }
        length => {
            frame.push(127);
            frame.extend_from_slice(&(length as u64).to_be_bytes());
        }
    }
    frame.extend_from_slice(payload);
    frame
}

fn refused(out: &mut impl io::Write, status: u16, why: &str) {
    let _ = crate::text::log_line::write_json_line(
        out,
        &serde_json::json!({"level":"warn","event":"websocket_refused","status":status,"reason":why}),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_websocket_refused_record_reaches_stderr_in_one_write() {
        let mut out = crate::text::log_line::recorder::WriteRecorder::default();
        let why = "the Origin header names a page this coordinator does not allow; ".repeat(3);
        refused(&mut out, 403, &why);
        assert_eq!(
            out.single_line(),
            serde_json::json!({"level":"warn","event":"websocket_refused","status":403,"reason":why})
        );
    }

    fn request(extra: &[(&str, &str)], without: &[&str]) -> Parsed {
        let mut head = String::from("GET / HTTP/1.1\r\n");
        let headers = [
            ("Host", "127.0.0.1:7341"),
            ("Upgrade", "websocket"),
            ("Connection", "keep-alive, Upgrade"),
            ("Sec-WebSocket-Version", "13"),
            ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ=="),
            (
                "Sec-WebSocket-Protocol",
                "langspan.v1, langspan.token.secret-token",
            ),
        ];
        for (name, value) in headers
            .iter()
            .filter(|(name, _)| !without.contains(name))
            .chain(extra)
        {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        parse_head(head.trim_end().as_bytes()).unwrap_or_else(|_| panic!("{head}"))
    }

    fn replacing<'a>(name: &'a str, value: &'a str) -> Parsed {
        request(&[(name, value)], &[name])
    }

    fn checked(request: &Parsed) -> Result<String, u16> {
        let origins = ["http://localhost:5173".to_owned()];
        let (clients, _) = tokens::Clients::with("web", "secret-token");
        check(
            request,
            "127.0.0.1:7341".parse().unwrap(),
            &origins,
            &clients,
        )
        .map_err(|(s, _)| s)
    }

    #[test]
    fn the_accept_key_matches_rfc_6455() {
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn a_handshake_with_a_loopback_host_a_listed_origin_and_a_token_is_accepted() {
        assert_eq!(
            checked(&request(&[], &[])).unwrap(),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
        assert!(checked(&request(&[("Origin", "http://localhost:5173")], &[])).is_ok());
        assert!(checked(&replacing("Host", "localhost:7341")).is_ok());
    }

    #[test]
    fn a_rebound_host_an_unlisted_origin_or_a_missing_token_is_refused() {
        for (name, value, status) in [
            ("Host", "evil.example:7341", 421),
            ("Host", "127.0.0.1:7342", 421),
            ("Origin", "http://evil.example", 403),
            ("Origin", "null", 403),
            ("Sec-WebSocket-Protocol", "langspan.v1", 401),
            (
                "Sec-WebSocket-Protocol",
                "langspan.v1, langspan.token.guess",
                401,
            ),
            ("Sec-WebSocket-Protocol", "langspan.token.secret-token", 400),
            ("Sec-WebSocket-Version", "8", 426),
            ("Upgrade", "h2c", 400),
            ("Sec-WebSocket-Key", "short", 400),
        ] {
            assert_eq!(
                checked(&replacing(name, value)),
                Err(status),
                "{name}: {value}"
            );
        }
        assert_eq!(checked(&request(&[], &["Host"])), Err(421));
    }

    #[tokio::test]
    async fn the_reader_unmasks_text_answers_pings_and_refuses_unmasked_or_oversized_frames() {
        let masked = |opcode: u8, payload: &[u8]| {
            let mask = [1u8, 2, 3, 4];
            let mut frame = vec![0x80 | opcode, 0x80 | payload.len() as u8];
            frame.extend_from_slice(&mask);
            frame.extend(payload.iter().zip(mask.iter().cycle()).map(|(b, k)| b ^ k));
            frame
        };
        let mut bytes = masked(0x9, b"hi");
        bytes.extend(masked(0xa, b""));
        bytes.extend(masked(0x1, br#"{"a":1}"#));
        bytes.extend(masked(0x8, &1000u16.to_be_bytes()));
        let mut reader = Reader(BufReader::new(bytes.as_slice()));
        assert!(matches!(reader.next().await.unwrap(), Incoming::Ping(p) if p == b"hi"));
        assert!(matches!(reader.next().await.unwrap(), Incoming::Text(t) if t == br#"{"a":1}"#));
        assert!(matches!(reader.next().await.unwrap(), Incoming::Closed));
        assert!(matches!(reader.next().await.unwrap(), Incoming::Closed));

        let mut huge = vec![0x81u8, 0xff];
        huge.extend_from_slice(&(MAX_FRAME_BYTES as u64 + 1).to_be_bytes());
        let mut fragment = masked(0x1, b"x");
        fragment[0] = 0x01;
        for bad in [&[0x81u8, 0x01, b'x'][..], &huge, &fragment] {
            assert!(Reader(BufReader::new(bad)).next().await.is_err());
        }
    }

    #[test]
    fn frames_carry_their_length_in_the_shortest_form() {
        assert_eq!(encode(0x1, b"ab"), [0x81, 2, b'a', b'b']);
        assert_eq!(encode(0x1, &[0; 300])[..4], [0x81, 126, 1, 44]);
        assert_eq!(encode(0x1, &[0; 70_000])[1], 127);
    }

    #[test]
    fn only_a_loopback_address_and_bounded_origins_are_accepted() {
        let settings = |address: &str, origins: &[&str]| Settings {
            address: address.parse().unwrap(),
            origins: origins.iter().map(|o| (*o).into()).collect(),
        };
        assert!(
            settings("127.0.0.1:0", &["http://localhost:5173"])
                .check()
                .is_ok()
        );
        assert!(settings("[::1]:7341", &[]).check().is_ok());
        for address in ["0.0.0.0:7341", "192.168.1.5:7341", "[::]:7341"] {
            let error = settings(address, &[]).check().unwrap_err().to_string();
            assert!(error.contains("not a loopback address"), "{error}");
        }
        assert!(settings("127.0.0.1:0", &["localhost"]).check().is_err());
    }

    #[tokio::test]
    async fn bind_returns_bound_listener_for_loopback_and_rejects_non_loopback() {
        assert!(bind(None).await.unwrap().is_none());
        let refused = bind(Some(Settings {
            address: "0.0.0.0:7341".parse().unwrap(),
            origins: Vec::new(),
        }))
        .await;
        assert!(refused.is_err());
        let bound = bind(Some(Settings {
            address: "127.0.0.1:0".parse().unwrap(),
            origins: Vec::new(),
        }))
        .await
        .unwrap();
        assert!(bound.is_some());
    }
}
