//! `langspan dashboard`: a read-only page of what the coordinator knows, for a
//! browser on this machine. One self-contained page, and one JSON view
//! fetched through the same socket client as every other interface.
//!
//! The listener is loopback-only unless the owner says otherwise. Every
//! request needs the per-run token; the `Host` header must name the address
//! the connection arrived at, which defeats DNS rebinding; only small `GET`
//! requests without a body are read, each within a deadline; and at most
//! `MAX_CONNECTIONS` are served at once. See ADR 0013.

use crate::{client, count, protocol::Request, value};

mod replay;
use langspan_core::{Command, DashboardEvent, DashboardEvents, Outcome};
use std::{
    fs,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

pub const DEFAULT_PORT: u16 = 7311;
/// Connections served at once; more are closed unanswered.
pub const MAX_CONNECTIONS: usize = 16;
/// The request line and headers together, at most.
pub const MAX_HEAD_BYTES: usize = 8 * 1024;
const MAX_HEADERS: usize = 64;
const IO_TIMEOUT: Duration = Duration::from_secs(2);
/// A whole request must arrive within this, however slowly it trickles.
const REQUEST_DEADLINE: Duration = Duration::from_secs(5);
/// The header a script sends the token in.
pub const TOKEN_HEADER: &str = "x-langspan-token";
/// The file `--open` hands the browser, so the token never appears in a
/// process's arguments, which other users of the machine can list.
const OPEN_FILE: &str = "dashboard-open.html";

/// The page: one inline style block, one inline script block, and markers
/// that `page` fills.
const SHELL: &str = include_str!("dashboard.html");
/// Fictional scenes for `--demo`, shown labeled as simulated. The live page
/// never contains them.
const DEMO_SCENES: &str = include_str!("dashboard-demo.js");
/// The brand lockup (mark and outlined wordmark), from the approved kit,
/// used as is.
const LOCKUP_LIGHT: &str = include_str!("../docs/assets/brand/langspan-lockup-light.svg");
const LOCKUP_DARK: &str = include_str!("../docs/assets/brand/langspan-lockup-dark.svg");
const MARK_MARKER: &str = "<!--langspan:brand-mark-->";
const DEMO_MARKER: &str = "/*langspan:demo-scenes*/";
/// The Live view (issue #491): its model, the renderer it shares with the
/// homepage hero, and the hero's styles, placed inside the page's one
/// script and one style block.
const LIVE_MODEL: &str = include_str!("dashboard-live.js");
const LIVE_VIEW: &str = include_str!("dashboard-live-view.js");
const LIVE_CSS: &str = include_str!("dashboard-live-view.css");
const LIVE_MODEL_MARKER: &str = "/*langspan:live-model*/";
const LIVE_VIEW_MARKER: &str = "/*langspan:live-view*/";
const LIVE_CSS_MARKER: &str = "/*langspan:live-view-css*/";
/// The Value view (issue #658): its model, its renderer and its styles,
/// placed the same way.
const VALUE_PARTS: [(&str, &str); 9] = [
    // The Moments view (issue #756): its model, renderer and styles.
    (
        "/*langspan:moments-model*/",
        include_str!("dashboard-moments.js"),
    ),
    (
        "/*langspan:moments-view*/",
        include_str!("dashboard-moments-view.js"),
    ),
    (
        "/*langspan:moments-view-css*/",
        include_str!("dashboard-moments.css"),
    ),
    // The Replay view (issue #495): its model and renderer.
    (
        "/*langspan:replay-model*/",
        include_str!("dashboard-replay.js"),
    ),
    (
        "/*langspan:replay-view*/",
        include_str!("dashboard-replay-view.js"),
    ),
    (
        "/*langspan:replay-view-css*/",
        include_str!("dashboard-replay.css"),
    ),
    (
        "/*langspan:value-model*/",
        include_str!("dashboard-value.js"),
    ),
    (
        "/*langspan:value-view*/",
        include_str!("dashboard-value-view.js"),
    ),
    (
        "/*langspan:value-view-css*/",
        include_str!("dashboard-value.css"),
    ),
];

pub struct Options {
    pub listen: SocketAddr,
    pub allow_network: bool,
    pub open: bool,
    /// Serve the simulated demonstration instead of the coordinator's view.
    pub demo: bool,
    /// The repository `/api/value` reads the history of.
    pub root: PathBuf,
    /// Its branch; `None` reads `origin/HEAD`.
    pub onto: Option<String>,
    /// The Claude Code folder, or why it is unknown.
    pub claude_dir: Result<PathBuf, String>,
    /// A benchmark results directory `/api/replay` reads two run records
    /// from; without it the Replay view is not offered.
    pub replay: Option<PathBuf>,
}

/// The kit's artwork as inline markup: every line after the header as the
/// file has it, without the namespace and fixed size a standalone file
/// needs, and hidden from assistive technology because the page names the
/// product in text.
fn brand_mark(svg: &str, class: &str) -> Result<String, crate::Error> {
    let unexpected = || "the brand file does not start with the kit's header";
    let (header, body) = svg.trim().split_once('\n').ok_or_else(unexpected)?;
    let view_box = header
        .strip_prefix("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"")
        .and_then(|rest| rest.split_once('"'))
        .filter(|(_, rest)| rest.ends_with(" fill=\"none\">"))
        .map(|(view_box, _)| view_box)
        .ok_or_else(unexpected)?;
    Ok(format!(
        "<svg class=\"{class}\" viewBox=\"{view_box}\" fill=\"none\" aria-hidden=\"true\" focusable=\"false\">\n{body}"
    ))
}

/// The page served at `/`: the live view, or with `demo` the same page and
/// renderer with the simulated scenes in place of the coordinator.
pub fn page(demo: bool) -> Result<String, crate::Error> {
    let markers = [
        MARK_MARKER,
        DEMO_MARKER,
        LIVE_MODEL_MARKER,
        LIVE_VIEW_MARKER,
        LIVE_CSS_MARKER,
    ];
    if markers
        .iter()
        .chain(VALUE_PARTS.iter().map(|(marker, _)| marker))
        .any(|marker| SHELL.matches(marker).count() != 1)
    {
        return Err(
            "the dashboard page must have one brand-mark, demo, live-model, live-view, \
             live-view-css, value-model, value-view and value-view-css marker each"
                .into(),
        );
    }
    let mark = format!(
        "{}{}",
        brand_mark(LOCKUP_LIGHT, "ls-mark ls-mark-light")?,
        brand_mark(LOCKUP_DARK, "ls-mark ls-mark-dark")?
    );
    let scenes = if demo {
        DEMO_SCENES
    } else {
        "const DEMO_SCENES = null;"
    };
    let page = SHELL
        .replace(MARK_MARKER, &mark)
        .replace(DEMO_MARKER, scenes)
        .replace(LIVE_MODEL_MARKER, LIVE_MODEL)
        .replace(LIVE_VIEW_MARKER, LIVE_VIEW)
        .replace(LIVE_CSS_MARKER, LIVE_CSS);
    Ok(VALUE_PARTS
        .iter()
        .fold(page, |page, (marker, part)| page.replace(marker, part)))
}

pub fn default_listen() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_PORT)
}

/// Refuse a non-loopback address unless the owner allowed it. Returns
/// whether a warning is due.
pub fn check_listen(listen: SocketAddr, allow_network: bool) -> Result<bool, crate::Error> {
    if listen.ip().is_loopback() {
        return Ok(false);
    }
    if !allow_network {
        return Err(format!(
            "refusing to listen on {listen}: it is not a loopback address. The dashboard shows \
             every session's task lines, files and messages. To reach it from another device, \
             forward the port over SSH (ssh -L {DEFAULT_PORT}:127.0.0.1:{DEFAULT_PORT} HOST) or \
             use a VPN to this machine; add --allow-network only if you accept that anyone who \
             can reach {listen} and learns the token can read it"
        )
        .into());
    }
    Ok(true)
}

struct Context {
    state_dir: PathBuf,
    token: String,
    csp: String,
    page: String,
    demo: bool,
    /// The local month last counted and its day starts, found once a month
    /// per run.
    month: Mutex<Option<(count::Month, Vec<u64>)>>,
    /// The coordinator's log as `/api/value` has folded it so far.
    log: Mutex<value::Log>,
    sources: value::Sources,
    replay: Option<PathBuf>,
}

/// Bind, print the URL, and serve until the process is stopped.
pub fn serve(state_dir: PathBuf, options: Options) -> Result<(), crate::Error> {
    let warn = check_listen(options.listen, options.allow_network)?;
    let token = random_token()?;
    let page = page(options.demo)?;
    let csp = content_security_policy(&page)?;
    let listener = TcpListener::bind(options.listen)
        .map_err(|error| format!("cannot listen on {}: {error}", options.listen))?;
    let bound = listener.local_addr()?;
    if warn {
        eprintln!(
            "{}",
            serde_json::json!({"level":"warn","event":"dashboard_on_network","address":bound.to_string(),
                "detail":"the dashboard is reachable beyond this machine; anyone with the token can read every session's work"})
        );
    }
    // An unspecified bind is reached locally through loopback.
    let visible = match bound.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => {
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), bound.port())
        }
        IpAddr::V6(ip) if ip.is_unspecified() => {
            SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), bound.port())
        }
        _ => bound,
    };
    let url = format!("http://{visible}/?t={token}");
    println!("{url}");
    io::stdout().flush()?;
    eprintln!(
        "{}",
        serde_json::json!({"level":"info","event":"dashboard_ready","address":bound.to_string(),
            "data": if options.demo { "simulated" } else { "coordinator" }})
    );
    if options.open
        && let Err(error) = open_browser(&state_dir, &url)
    {
        eprintln!(
            "{}",
            serde_json::json!({"level":"warn","event":"dashboard_open_failed","detail":error.to_string()})
        );
    }
    let context = Arc::new(Context {
        state_dir: state_dir.clone(),
        token,
        csp,
        page,
        demo: options.demo,
        month: Mutex::new(None),
        log: Mutex::new(value::Log::default()),
        sources: value::Sources {
            state_dir,
            root: options.root,
            onto: options.onto,
            claude_dir: options.claude_dir,
            github: Default::default(),
        },
        replay: options.replay,
    });
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let stream = match stream {
            Ok(stream) => stream,
            Err(error) => {
                eprintln!(
                    "{}",
                    serde_json::json!({"level":"warn","event":"dashboard_accept_failed","detail":error.to_string()})
                );
                // A persistent failure such as running out of descriptors
                // must not spin.
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::SeqCst);
            drop(stream);
            continue;
        }
        let context = context.clone();
        let slot = Slot(active.clone());
        let spawned = std::thread::Builder::new()
            .name("langspan-dashboard".into())
            .spawn(move || {
                let _slot = slot;
                let _ = connection(stream, &context); // The client went away.
            });
        if let Err(error) = spawned {
            eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"dashboard_thread_failed","detail":error.to_string()})
            );
        }
    }
    Ok(())
}

/// Releases a connection slot however its thread ends.
struct Slot(Arc<AtomicUsize>);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(crate) struct Reply {
    pub(crate) status: u16,
    content_type: &'static str,
    body: Vec<u8>,
    allow: bool,
}

impl Reply {
    fn text(status: u16, message: &str) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8",
            body: format!("{message}\n").into_bytes(),
            allow: false,
        }
    }
}

fn connection(mut stream: TcpStream, context: &Context) -> io::Result<()> {
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let arrived = stream.local_addr()?;
    let reply = match read_head(&mut stream) {
        Ok(head) => match parse_head(&head) {
            Ok(request) => route(&request, arrived, context),
            Err(reply) => reply,
        },
        Err(reply) => reply,
    };
    write_reply(&mut stream, &reply, &context.csp)?;
    // Closing with unread input would reset the connection and could
    // discard the reply before the client reads it: read what is left, within
    // bounds, first.
    stream.shutdown(std::net::Shutdown::Write)?;
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    let mut drained = 0;
    let mut chunk = [0u8; 4096];
    while drained < 64 * 1024 {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => drained += read,
        }
    }
    Ok(())
}

/// The request line and headers, bounded in size and in total time.
fn read_head(stream: &mut TcpStream) -> Result<Vec<u8>, Reply> {
    let deadline = Instant::now() + REQUEST_DEADLINE;
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| Reply::text(408, "request not received in time"))?;
        stream
            .set_read_timeout(Some(left.min(IO_TIMEOUT)))
            .map_err(|_| Reply::text(500, "cannot set a read deadline"))?;
        let read = match stream.read(&mut chunk) {
            Ok(0) => return Err(Reply::text(400, "incomplete request")),
            Ok(read) => read,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(Reply::text(408, "request not received in time"));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(Reply::text(400, "unreadable request")),
        };
        head.extend_from_slice(&chunk[..read]);
        if let Some(end) = head.windows(4).position(|window| window == b"\r\n\r\n") {
            if end + 4 > MAX_HEAD_BYTES {
                return Err(Reply::text(431, "request header too large"));
            }
            // Anything after the head is a body, refused by its headers, or
            // a pipelined request, which is not served.
            head.truncate(end);
            return Ok(head);
        }
        if head.len() > MAX_HEAD_BYTES {
            return Err(Reply::text(431, "request header too large"));
        }
    }
}

pub(crate) struct Parsed {
    pub(crate) method: String,
    path: String,
    query: String,
    /// Lower-case names.
    headers: Vec<(String, String)>,
}

impl Parsed {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

pub(crate) fn parse_head(head: &[u8]) -> Result<Parsed, Reply> {
    let bad = || Reply::text(400, "malformed request");
    let text = std::str::from_utf8(head).map_err(|_| bad())?;
    let mut lines = text.split("\r\n");
    let line = lines.next().ok_or_else(bad)?;
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad());
    };
    if !matches!(version, "HTTP/1.0" | "HTTP/1.1") || !target.starts_with('/') {
        return Err(bad());
    }
    let mut headers = Vec::new();
    for line in lines {
        let (name, value) = line.split_once(':').ok_or_else(bad)?;
        if name.is_empty() || name.bytes().any(|byte| byte <= b' ' || byte >= 0x7f) {
            return Err(bad());
        }
        let name = name.to_ascii_lowercase();
        if name == "host" && headers.iter().any(|(key, _)| key == "host") {
            return Err(bad());
        }
        headers.push((name, value.trim().to_owned()));
        if headers.len() > MAX_HEADERS {
            return Err(Reply::text(431, "too many request headers"));
        }
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Ok(Parsed {
        method: method.into(),
        path: path.into(),
        query: query.into(),
        headers,
    })
}

/// The `Host` values a browser sends for the address it connected to.
pub(crate) fn host_allowed(host: &str, arrived: SocketAddr) -> bool {
    let port = arrived.port();
    host == arrived.to_string()
        || (arrived.ip().is_loopback() && host == format!("localhost:{port}"))
}

pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |difference, (x, y)| difference | (x ^ y))
            == 0
}

fn route(request: &Parsed, arrived: SocketAddr, context: &Context) -> Reply {
    if request.method != "GET" {
        return Reply {
            allow: true,
            ..Reply::text(405, "only GET is served")
        };
    }
    let has_body = request
        .header("content-length")
        .is_some_and(|length| length != "0")
        || request.header("transfer-encoding").is_some();
    if has_body {
        return Reply::text(413, "a request body is not accepted");
    }
    if !request
        .header("host")
        .is_some_and(|host| host_allowed(host, arrived))
    {
        return Reply::text(
            421,
            "the Host header does not name this dashboard's address; open the URL langspan dashboard printed",
        );
    }
    if !matches!(
        request.path.as_str(),
        "/" | "/api/state" | "/api/events" | "/api/value" | "/api/replay"
    ) {
        return Reply::text(404, "not found");
    }
    let supplied = request
        .query
        .split('&')
        .find_map(|pair| pair.strip_prefix("t="))
        .or_else(|| request.header(TOKEN_HEADER));
    match supplied {
        None => {
            return Reply::text(
                401,
                "this dashboard needs its access token: open the URL langspan dashboard printed",
            );
        }
        Some(token) if !same(token, &context.token) => {
            return Reply::text(
                403,
                "wrong access token: open the URL this run of langspan dashboard printed",
            );
        }
        Some(_) => {}
    }
    if request.path == "/" {
        return Reply {
            status: 200,
            content_type: "text/html; charset=utf-8",
            body: context.page.as_bytes().to_vec(),
            allow: false,
        };
    }
    // Benchmark records, not the coordinator's: served with or without --demo.
    if request.path == "/api/replay" {
        return match &context.replay {
            Some(dir) => json_reply(200, &replay::read(dir)),
            None => Reply::text(
                404,
                "no replay: start langspan dashboard with --replay DIR, a benchmark results directory",
            ),
        };
    }
    if context.demo {
        return Reply::text(
            404,
            "this dashboard serves simulated data only; run langspan dashboard without --demo for the coordinator's view",
        );
    }
    if request.path == "/api/events" {
        return events(context, &request.query);
    }
    if request.path == "/api/value" {
        return value_reply(context);
    }
    state(context)
}

/// How long one `/api/value` request may spend reading the log; the next
/// request carries on where it stopped.
const LOG_DEADLINE: Duration = Duration::from_secs(10);

/// `/api/value` (issue #669): the log read on from where the last request
/// stopped, then the figures.
fn value_reply(context: &Context) -> Reply {
    let now_ms = crate::store::wall_now_ms();
    let queue = crate::landing::queued_landings(&context.state_dir);
    let sources = value::read(&context.sources, now_ms, queue);
    let Ok(mut log) = context.log.lock() else {
        return Reply::text(
            500,
            "the value view's log was poisoned; restart langspan dashboard",
        );
    };
    let deadline = Instant::now() + LOG_DEADLINE;
    let read = loop {
        let after = log.next;
        let request = Request::new("read", Command::Events { after, limit: 1000 });
        match client::call(&context.state_dir, &request).map(|r| r.outcome) {
            Ok(Outcome::Events { events }) if events.is_empty() => break Ok(true),
            Ok(Outcome::Events { events }) => events.iter().for_each(|event| log.add(event)),
            Ok(Outcome::Error { code, message }) => break Err(format!("{code}: {message}")),
            Ok(_) => break Err("the coordinator answered with something other than events; restart the daemon after upgrading LangSpan".into()),
            Err(error) => break Err(error.to_string()),
        }
        if Instant::now() >= deadline {
            break Ok(false);
        }
    };
    let log = read.map(|complete| (&mut *log, complete));
    json_reply(200, &value::answer(log, &sources, now_ms))
}

/// The coordinator's view through the ordinary socket client.
fn state(context: &Context) -> Reply {
    let state_dir = context.state_dir.as_path();
    let request = Request::new("read", Command::Dashboard);
    let (status, body) = match client::call(state_dir, &request) {
        Ok(response) => match response.outcome {
            Outcome::Dashboard { dashboard } => {
                // The install command for each uncovered host, naming this
                // coordinator's state directory (roadmap A7).
                let advice: serde_json::Map<String, serde_json::Value> = dashboard
                    .uninstalled_hosts
                    .iter()
                    .map(|host| {
                        (
                            host.clone(),
                            crate::install::detect::preview_command(host, state_dir).into(),
                        )
                    })
                    .collect();
                (
                    200,
                    serde_json::json!({
                        "available": true,
                        "dashboard": dashboard,
                        "install_advice": advice,
                        // This local month's refusals (roadmap H5).
                        "refusals_this_month": month_count(context),
                    }),
                )
            }
            Outcome::Error { code, message } => (
                503,
                serde_json::json!({"available": false, "error": format!("{code}: {message}")}),
            ),
            _ => (
                503,
                serde_json::json!({"available": false, "error": "the coordinator answered with something other than a dashboard view; restart the daemon after upgrading LangSpan"}),
            ),
        },
        Err(error) => (
            503,
            serde_json::json!({"available": false, "error": error.to_string()}),
        ),
    };
    json_reply(status, &body)
}

/// Markup characters are escaped even inside JSON strings, so the body
/// cannot be read as HTML whatever a client does with it.
fn json_reply(status: u16, body: &serde_json::Value) -> Reply {
    let json = body
        .to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    Reply {
        status,
        content_type: "application/json; charset=utf-8",
        body: json.into_bytes(),
        allow: false,
    }
}

/// Rows a page holds unless the query says otherwise.
const FEED_LIMIT: u32 = 100;

/// `after` and `limit` from the query, defaulting to 0 and `FEED_LIMIT`;
/// `limit` within the store's own bound of 1 to 1000.
fn feed_query(query: &str) -> Result<(u64, u32), String> {
    let (mut after, mut limit) = (0, FEED_LIMIT);
    for pair in query.split('&') {
        if let Some(value) = pair.strip_prefix("after=") {
            after = value
                .parse()
                .map_err(|_| format!("after must be a whole number between 0 and {}", u64::MAX))?;
        } else if let Some(value) = pair.strip_prefix("limit=") {
            limit = value
                .parse()
                .ok()
                .filter(|limit| (1..=1000).contains(limit))
                .ok_or("limit must be a whole number between 1 and 1000")?;
        }
    }
    Ok((after, limit))
}

/// One row per recorded event, reduced to an allowlist: its type, the first
/// session, workspace and time it names (breadth first, so a field of the
/// event wins over one nested in it), every `path` and `paths` it carries,
/// and the typed Live view facts of `DashboardEvent::detail`. Nothing else, so
/// prompt summaries, message and note text, task lines, payloads and any
/// field added later are never served.
fn feed_page(after: u64, events: &[langspan_core::RecordedEvent]) -> DashboardEvents {
    use serde_json::Value;
    let rows = events.iter().map(|recorded| {
        let value = serde_json::to_value(&recorded.event).unwrap_or_default();
        let mut queue = std::collections::VecDeque::from([&value]);
        let (mut session_id, mut workspace_id, mut at_ms) = (None, None, None);
        let mut paths = Vec::new();
        while let Some(next) = queue.pop_front() {
            match next {
                Value::Object(fields) => {
                    for (key, field) in fields {
                        match (key.as_str(), field) {
                            ("session_id", Value::String(id)) => {
                                session_id = session_id.or(Some(id.as_str()));
                            }
                            ("workspace_id", Value::String(id)) => {
                                workspace_id = workspace_id.or(Some(id.as_str()));
                            }
                            ("at_ms" | "observed_at_ms", Value::Number(ms)) => {
                                at_ms = at_ms.or_else(|| ms.as_u64());
                            }
                            ("path", Value::String(path)) => paths.push(path.clone()),
                            ("paths", Value::Array(items)) => paths
                                .extend(items.iter().filter_map(Value::as_str).map(str::to_owned)),
                            // Other sessions' holdings, not this event's files.
                            ("concurrent_holders", _) => {}
                            _ => queue.push_back(field),
                        }
                    }
                }
                Value::Array(items) => queue.extend(items),
                _ => {}
            }
        }
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        DashboardEvent::new(recorded.seq, kind, session_id, workspace_id, at_ms, paths)
            .detail(&recorded.event)
    });
    DashboardEvents::new(after, rows.collect())
}

/// How long Git may take to say which of a page's paths it ignores.
const IGNORE_DEADLINE: Duration = Duration::from_secs(2);

/// Drops from a page the paths Git ignores in their workspace, such as a
/// build output under `target/`, which the observer's
/// `ls-files --exclude-standard` already leaves out of every other view. A
/// workspace whose root the coordinator doesn't name, or whose Git doesn't
/// answer, keeps its paths: this only tidies what is drawn.
fn hide_ignored(state_dir: &Path, rows: &mut [DashboardEvent]) {
    use std::collections::{BTreeSet, HashMap};
    if rows.iter().all(|row| row.paths.is_empty()) {
        return;
    }
    let request = Request::new("read", Command::Dashboard);
    let Ok(Outcome::Dashboard { dashboard }) = client::call(state_dir, &request).map(|r| r.outcome)
    else {
        return;
    };
    let sessions: HashMap<&str, &str> = (dashboard.agents.iter())
        .filter_map(|a| Some((a.session_id.as_deref()?, a.workspace_id.as_str())))
        .collect();
    let places = workspaces_of(rows, &sessions);
    let mut asked: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for (row, workspace) in rows.iter().zip(&places) {
        let Some(workspace) = workspace else { continue };
        // Only paths inside the root; Git refuses the whole call otherwise.
        asked.entry(workspace).or_default().extend(
            row.paths
                .iter()
                .map(String::as_str)
                .filter(|p| !Path::new(p).is_absolute() && !p.split('/').any(|part| part == "..")),
        );
    }
    let deadline = Instant::now() + IGNORE_DEADLINE;
    let mut ignored: HashMap<String, BTreeSet<String>> = HashMap::new();
    for workspace in &dashboard.workspaces {
        let Some(paths) = asked.get(workspace.workspace_id.as_str()) else {
            continue;
        };
        let mut found = BTreeSet::new();
        for chunk in paths.iter().copied().collect::<Vec<_>>().chunks(256) {
            // One path a line, as given; one Git still quotes (a control
            // character) matches nothing and stays shown.
            let args = [&["-c", "core.quotePath=false", "check-ignore", "--"], chunk].concat();
            let root = Path::new(&workspace.root);
            // Exit 0 names the ignored paths; 1 means none is.
            if let Ok((status, out)) = crate::git::run_with_env(root, &args, &[], deadline, 1 << 20)
                && status.success()
            {
                found.extend(String::from_utf8_lossy(&out).lines().map(str::to_owned));
            }
        }
        ignored.insert(workspace.workspace_id.clone(), found);
    }
    drop_paths(rows, &places, &ignored);
}

/// Each row's workspace: its own, else its session's, from this page's rows
/// or the coordinator's `sessions` (a read names no workspace).
fn workspaces_of(
    rows: &[DashboardEvent],
    sessions: &std::collections::HashMap<&str, &str>,
) -> Vec<Option<String>> {
    let mut seen: std::collections::HashMap<&str, &str> = sessions.clone();
    for row in rows {
        if let (Some(session), Some(workspace)) = (&row.session_id, &row.workspace_id) {
            seen.insert(session, workspace);
        }
    }
    let session = |row: &DashboardEvent| row.session_id.as_deref().and_then(|s| seen.get(s));
    (rows.iter())
        .map(|row| {
            row.workspace_id
                .clone()
                .or_else(|| session(row).map(|w| (*w).to_owned()))
        })
        .collect()
}

/// Removes each row's paths named for its workspace (`places`, row by row)
/// in `ignored`.
fn drop_paths(
    rows: &mut [DashboardEvent],
    places: &[Option<String>],
    ignored: &std::collections::HashMap<String, std::collections::BTreeSet<String>>,
) {
    for (row, place) in rows.iter_mut().zip(places) {
        if let Some(gone) = place.as_ref().and_then(|w| ignored.get(w)) {
            row.paths.retain(|p| !gone.contains(p));
        }
    }
}

/// A page of the coordinator's event log, `/api/events` (issue #500).
fn events(context: &Context, query: &str) -> Reply {
    let (after, limit) = match feed_query(query) {
        Ok(asked) => asked,
        Err(message) => return Reply::text(400, &message),
    };
    let request = Request::new("read", Command::Events { after, limit });
    let (status, body) = match client::call(&context.state_dir, &request) {
        Ok(response) => match response.outcome {
            Outcome::Events { events } => {
                let mut page = feed_page(after, &events);
                hide_ignored(&context.state_dir, &mut page.events);
                (
                    200,
                    serde_json::json!({"available": true, "version": page.version,
                        "next": page.next, "events": page.events}),
                )
            }
            Outcome::Error { code, message } => (
                503,
                serde_json::json!({"available": false, "error": format!("{code}: {message}")}),
            ),
            _ => (
                503,
                serde_json::json!({"available": false, "error": "the coordinator answered with something other than events; restart the daemon after upgrading LangSpan"}),
            ),
        },
        Err(error) => (
            503,
            serde_json::json!({"available": false, "error": error.to_string()}),
        ),
    };
    json_reply(status, &body)
}

/// This local month's refusal count, the fields `langspan count --json`
/// prints with its label and the disclaimer (H5), or `{"error": ...}` when it cannot be read.
fn month_count(context: &Context) -> serde_json::Value {
    let answer = (|| -> Result<count::MonthCount, crate::Error> {
        let month = count::month(None, crate::store::wall_now_ms())?;
        let mut cached = context
            .month
            .lock()
            .map_err(|_| "the month cache was poisoned")?;
        let days = match cached.as_ref() {
            Some((seen, days)) if *seen == month => days.clone(),
            _ => {
                let days = count::day_starts(month)?;
                *cached = Some((month, days.clone()));
                days
            }
        };
        drop(cached);
        count::ask(&context.state_dir, month, days)
    })();
    match answer {
        Ok(answer) => {
            let label = count::Month::parse(&answer.month)
                .map(count::Month::label)
                .unwrap_or_default();
            let mut value = serde_json::to_value(&answer).unwrap_or_default();
            value["line"] = answer.summary(&label).into();
            value["label"] = label.into();
            value["note"] = count::DISCLAIMER.into();
            value
        }
        Err(error) => serde_json::json!({"error": error.to_string()}),
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Content Too Large",
        421 => "Misdirected Request",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
}

fn write_reply(stream: &mut TcpStream, reply: &Reply, csp: &str) -> io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         Content-Security-Policy: {csp}\r\nX-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\n\
         Cross-Origin-Resource-Policy: same-origin\r\nConnection: close\r\n",
        reply.status,
        reason(reply.status),
        reply.content_type,
        reply.body.len()
    );
    if reply.allow {
        head.push_str("Allow: GET\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&reply.body)?;
    stream.flush()
}

/// Allow exactly the page's own script and style, by hash, and nothing from
/// anywhere else.
fn content_security_policy(page: &str) -> Result<String, crate::Error> {
    let inline = |open: &str, close: &str| -> Result<String, crate::Error> {
        let start = page
            .find(open)
            .ok_or("the dashboard page has no inline block")?
            + open.len();
        let end = start
            + page[start..]
                .find(close)
                .ok_or("the dashboard page has an unclosed inline block")?;
        if page[end..].contains(open) {
            return Err("the dashboard page must have one script and one style block".into());
        }
        Ok(format!(
            "'sha256-{}'",
            base64(&crate::sha256::digest(&page.as_bytes()[start..end]))
        ))
    };
    Ok(format!(
        "default-src 'none'; script-src {}; style-src {}; connect-src 'self'; img-src 'none'; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        inline("<script>", "</script>")?,
        inline("<style>", "</style>")?
    ))
}

pub(crate) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for index in 0..4 {
            if index <= chunk.len() {
                text.push(char::from(
                    ALPHABET[((n >> (18 - 6 * index)) & 63) as usize],
                ));
            } else {
                text.push('=');
            }
        }
    }
    text
}

/// 256 bits from the operating system, as hex. No randomness, no dashboard.
pub(crate) fn random_token() -> Result<String, crate::Error> {
    let mut bytes = [0u8; 32];
    #[cfg(unix)]
    let read = fs::File::open("/dev/urandom").and_then(|mut source| source.read_exact(&mut bytes));
    #[cfg(windows)]
    let read = langspan_windows::fill_random(&mut bytes);
    read.map_err(|error| format!("cannot read randomness for the access token: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Hand the browser an owner-only file that forwards to the URL, then
/// remove the file once the browser has had time to read it.
fn open_browser(state_dir: &Path, url: &str) -> Result<(), crate::Error> {
    let directory = crate::local::prepare_directory(state_dir)?;
    let path = directory.join(OPEN_FILE);
    let mut file = crate::local::private_file(&path, true)?;
    file.set_len(0)?;
    file.write_all(
        format!(
            "<!doctype html><meta charset=\"utf-8\"><meta name=\"referrer\" content=\"no-referrer\">\
             <meta http-equiv=\"refresh\" content=\"0; url={url}\"><title>LangSpan dashboard</title>\
             <a href=\"{url}\">Open the LangSpan dashboard</a>\n"
        )
        .as_bytes(),
    )?;
    drop(file);
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(opener)
        .arg(&path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot run {opener}: {error}; open the printed URL yourself"))?;
    std::thread::Builder::new()
        .name("langspan-dashboard-open".into())
        .spawn(move || {
            let _ = child.wait();
            std::thread::sleep(Duration::from_secs(30));
            let _ = fs::remove_file(path);
        })?;
    Ok(())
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
    fn the_policy_names_the_page_blocks_by_hash_and_nothing_inline_otherwise() {
        for demo in [false, true] {
            let csp = content_security_policy(&page(demo).unwrap()).unwrap();
            assert!(!csp.contains("unsafe"), "{csp}");
            assert!(csp.contains("default-src 'none'"), "{csp}");
            assert!(csp.contains("img-src 'none'"), "{csp}");
            assert!(csp.contains("connect-src 'self'"), "{csp}");
            assert_eq!(csp.matches("'sha256-").count(), 2, "{csp}");
        }
    }

    /// The hash covers exactly the served block: one changed byte in it
    /// changes the policy.
    #[test]
    fn the_policy_hashes_follow_the_served_blocks() {
        let live = page(false).unwrap();
        let demo = page(true).unwrap();
        let script = |csp: &str| {
            csp.split("script-src ")
                .nth(1)
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_owned()
        };
        let style = |csp: &str| {
            csp.split("style-src ")
                .nth(1)
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_owned()
        };
        let (live_csp, demo_csp) = (
            content_security_policy(&live).unwrap(),
            content_security_policy(&demo).unwrap(),
        );
        assert_ne!(
            script(&live_csp),
            script(&demo_csp),
            "the demo script differs"
        );
        assert_eq!(style(&live_csp), style(&demo_csp), "one style serves both");
        let start = live.find("<script>").unwrap() + "<script>".len();
        let end = live.find("</script>").unwrap();
        let expected = format!(
            "'sha256-{}'",
            base64(&crate::sha256::digest(&live.as_bytes()[start..end]))
        );
        assert_eq!(script(&live_csp), expected);
    }

    /// The live page carries the renderer and never the simulated scenes;
    /// the demonstration carries both and says it is simulated.
    #[test]
    fn the_live_page_never_contains_the_demo_scenes() {
        let live = page(false).unwrap();
        let demo = page(true).unwrap();
        let sentinel = "langspan-demo-scenes-v1";
        assert!(DEMO_SCENES.contains(sentinel));
        for closing in ["</script", "<script", "<!--"] {
            assert!(
                !DEMO_SCENES.to_ascii_lowercase().contains(closing),
                "the scenes would end the script block early: {closing}"
            );
        }
        assert!(
            !live.contains(sentinel),
            "the live page loads demo fixtures"
        );
        assert!(demo.contains(sentinel));
        assert!(live.contains("const DEMO_SCENES = null;"));
        for composed in [&live, &demo] {
            assert!(!composed.contains(MARK_MARKER) && !composed.contains(DEMO_MARKER));
            assert_eq!(composed.matches("<script>").count(), 1);
            assert_eq!(composed.matches("<style>").count(), 1);
        }
        assert!(demo.contains("Simulated data"));
    }

    /// Both pages carry the Live view's model, its shared renderer and its
    /// styles inside the one script and one style block, so the policy
    /// still names exactly two hashes; no included file can end its block.
    #[test]
    fn the_page_carries_the_live_view_inside_its_two_blocks() {
        for (file, closing) in [
            (LIVE_MODEL, "</script"),
            (LIVE_VIEW, "</script"),
            (LIVE_CSS, "</style"),
        ] {
            for bad in [closing, "<script", "<!--"] {
                assert!(
                    !file.to_ascii_lowercase().contains(bad),
                    "an included file would end its block early: {bad}"
                );
            }
        }
        for composed in [page(false).unwrap(), page(true).unwrap()] {
            let script = &composed[composed.find("<script>").unwrap()..];
            let style =
                &composed[composed.find("<style>").unwrap()..composed.find("</style>").unwrap()];
            assert!(script.contains("var LangSpanLive = (function"));
            assert!(script.contains("var LangSpanLiveView = (function"));
            assert!(style.contains(".live-canvas{"));
            for marker in [LIVE_MODEL_MARKER, LIVE_VIEW_MARKER, LIVE_CSS_MARKER] {
                assert!(!composed.contains(marker), "{marker} left in the page");
            }
            assert_eq!(composed.matches("<script>").count(), 1);
            assert_eq!(composed.matches("<style>").count(), 1);
            assert!(composed.contains("data-live-view"));
        }
    }

    /// The Value view's model, renderer and styles ride in the same two
    /// blocks: none can end its block, and no marker is left in the page.
    #[test]
    fn the_page_carries_the_value_view_inside_its_two_blocks() {
        for (marker, part) in VALUE_PARTS {
            for bad in ["</script", "</style", "<script", "<!--"] {
                assert!(
                    !part.to_ascii_lowercase().contains(bad),
                    "{marker}'s file would end its block early: {bad}"
                );
            }
        }
        for composed in [page(false).unwrap(), page(true).unwrap()] {
            let script = &composed[composed.find("<script>").unwrap()..];
            let style =
                &composed[composed.find("<style>").unwrap()..composed.find("</style>").unwrap()];
            assert!(script.contains("var LangSpanValue = (function"));
            assert!(script.contains("function renderValue()"));
            assert!(style.contains("#value-view {"));
            for (marker, _) in VALUE_PARTS {
                assert!(!composed.contains(marker), "{marker} left in the page");
            }
            assert_eq!(composed.matches("<script>").count(), 1);
            assert_eq!(composed.matches("<style>").count(), 1);
        }
    }

    /// The layout rules a review found missing, checked as text in the
    /// composed style because no browser runs in the suite: the view tabs
    /// change their background at once (eased, a label was drawn in its own
    /// background's color mid-change at 1440 px), and at 390 px the view,
    /// the title bar and the camera toolbar shrink or wrap instead of
    /// scrolling the page sideways. The title bar names no branch since the
    /// owner's design pass (issue #730), so it only has to wrap.
    #[test]
    fn the_page_keeps_tab_labels_visible_and_fits_a_phone_width() {
        let composed = page(false).unwrap();
        let style =
            &composed[composed.find("<style>").unwrap()..composed.find("</style>").unwrap()];
        for rule in [
            ".views .button { transition: none; }",
            ".live{width:min(1440px,100%);min-width:0;",
            ".live-bar{min-height:42px;display:flex;flex-wrap:wrap;",
            ".live-tools{position:static;flex-wrap:wrap;",
        ] {
            assert!(style.contains(rule), "missing: {rule}");
        }
    }

    /// Quoted names the script passes to `call`, such as `byId('scope')`.
    fn quoted_arguments<'a>(script: &'a str, call: &str) -> Vec<&'a str> {
        script
            .match_indices(call)
            .filter_map(|(at, _)| {
                let rest = &script[at + call.len()..];
                rest.strip_prefix('\'')
                    .and_then(|rest| rest.split_once('\''))
                    .map(|(name, _)| name)
            })
            .collect()
    }

    /// Every element the script looks up and every icon it draws exists in
    /// the page, so a typo fails here instead of in a browser.
    #[test]
    fn every_element_and_icon_the_script_names_exists() {
        let page = page(true).unwrap();
        let script = &page[page.find("<script>").unwrap()..];
        let ids = quoted_arguments(script, "byId(");
        assert!(ids.len() > 30, "{ids:?}");
        for id in ids {
            assert!(
                page.contains(&format!("id=\"{id}\"")),
                "no element with id {id}"
            );
        }
        let mut icons = quoted_arguments(script, "icon(");
        // Icons named in tables of marks, records and panel titles.
        for table in [", '", "icon: '"] {
            for name in quoted_arguments(script, table) {
                if page.contains(&format!("data-icon=\"{name}\"")) {
                    icons.push(name);
                }
            }
        }
        for name in [
            "ban", "lock", "edit", "layers", "notice", "peer", "dot", "check", "fail", "warn",
            "land", "turn", "message", "note", "machine", "scope", "inspect", "health", "users",
            "file", "down", "right",
        ] {
            assert!(
                page.contains(&format!("data-icon=\"{name}\"")),
                "no icon {name}"
            );
        }
        for name in icons {
            assert!(
                page.contains(&format!("data-icon=\"{name}\"")),
                "no icon {name}"
            );
        }
    }

    /// The lockup is the approved kit's artwork, line for line after its
    /// header, in both themes; nothing is redrawn.
    #[test]
    fn the_brand_mark_is_the_kits_artwork_unchanged() {
        let live = page(false).unwrap();
        for file in [LOCKUP_LIGHT, LOCKUP_DARK] {
            let lines: Vec<&str> = file.trim().lines().skip(1).collect();
            assert!(lines.iter().filter(|line| line.contains("<path ")).count() >= 4);
            assert!(
                live.contains(&lines.join("\n")),
                "the artwork is embedded whole"
            );
        }
        assert!(live.contains("viewBox=\"0 0 288 80\""));
        assert!(live.contains("ls-mark-light") && live.contains("ls-mark-dark"));
        assert!(
            brand_mark("<svg>", "x").is_err(),
            "an unexpected file fails loudly"
        );
        assert!(
            brand_mark("<svg viewBox=\"0 0 1 1\">\n<path/>\n</svg>", "x").is_err(),
            "a header without the kit's namespace and fill fails loudly"
        );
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

    /// Paths Git ignores leave only their own workspace's rows; a row that
    /// names no workspace is its session's, from the page or the coordinator.
    #[test]
    fn ignored_paths_leave_only_their_workspaces_rows() {
        let row = |session: &str, workspace: Option<&str>| {
            DashboardEvent::new(
                1,
                "operation_observed",
                Some(session),
                workspace,
                Some(5),
                vec!["target/out.md".into(), "src/a.rs".into()],
            )
        };
        let mut rows = [
            row("s1", Some("work")),
            row("s2", Some("other")),
            row("s1", None),
            row("s3", None),
            row("s4", None),
        ];
        let known = [("s3", "work")].into();
        let places = workspaces_of(&rows, &known);
        assert_eq!(
            places,
            [
                Some("work"),
                Some("other"),
                Some("work"),
                Some("work"),
                None
            ]
            .map(|w| w.map(str::to_owned))
        );
        let ignored = [("work".to_owned(), ["target/out.md".to_owned()].into())].into();
        drop_paths(&mut rows, &places, &ignored);
        let kept: Vec<usize> = rows.iter().map(|r| r.paths.len()).collect();
        assert_eq!(kept, [1, 2, 1, 1, 2]);
        assert_eq!(rows[0].paths, ["src/a.rs"]);
    }

    /// The `/api/events` page (issue #500), version 2 (issue #491): one row
    /// per stored event in seq order, each an allowlist projection. Prompt
    /// summaries, message text, task lines, publication payloads and input
    /// digests are never in it; an operation's time is its `observed_at_ms`.
    #[test]
    fn the_event_feed_keeps_ids_times_and_paths_and_drops_every_text() {
        use langspan_core::{DASHBOARD_PATHS, DASHBOARD_TEXT, RecordedEvent};
        let long = "d/".repeat(DASHBOARD_TEXT);
        let many: Vec<String> = (0..DASHBOARD_PATHS + 2)
            .map(|n| format!("f{n}.rs"))
            .collect();
        let mut leased = many.clone();
        leased[0] = long.clone();
        let events = [
            serde_json::json!({"type": "session_prompted", "session_id": "s1",
                "summary": "SECRET-PROMPT", "at_ms": 5, "generation": 1}),
            serde_json::json!({"type": "message_sent", "at_ms": 6, "message": {
                "message_id": "m1", "workspace_id": "work", "from": "s1",
                "to": {"kind": "everyone"}, "text": "SECRET-MESSAGE", "paths": ["a.rs"]}}),
            serde_json::json!({"type": "remote_published", "workspace_id": "work", "sequence": 1,
                "signature": "SECRET-SIGNATURE", "payload": "SECRET-PAYLOAD", "published_at_ms": 7}),
            serde_json::json!({"type": "intent_set", "intent": {"session_id": "s1",
                "workspace_id": "work", "paths": ["b.rs"], "summary": "SECRET-TASK", "generation": 1}}),
            serde_json::json!({"type": "lease_granted", "lease": {"lease_id": "l1",
                "session_id": "s1", "workspace_id": "work", "paths": leased,
                "generation": 1, "expires_at_ms": 9, "status": "active"}}),
            serde_json::json!({"type": "booted", "generation": 2}),
            serde_json::json!({"type": "write_refused", "session_id": "s2", "workspace_id": "work",
                "kind": "stale_base", "paths": ["b.rs"], "peer_session_id": "s1",
                "input_digest": "SECRET-DIGEST", "at_ms": 10, "generation": 2}),
            serde_json::json!({"type": "operation_observed", "observation": {
                "observation_id": "o1", "session_id": "s2", "workspace_id": "work",
                "operation_id": "op1", "source": "codex", "tool": "Edit", "paths": ["b.rs"],
                "result": "succeeded", "lease_id": "l2", "lease_relation": "current",
                "concurrent_holders": [{"lease_id": "l1", "session_id": "s1", "paths": ["c.rs"]}],
                "observed_at_ms": 11, "generation": 2}}),
        ];
        let recorded: Vec<RecordedEvent> = events
            .into_iter()
            .zip(41..)
            .map(|(event, seq)| RecordedEvent {
                seq,
                event: serde_json::from_value(event).unwrap(),
            })
            .collect();
        let page = serde_json::to_value(feed_page(40, &recorded)).unwrap();
        let mut clipped: String = long.chars().take(DASHBOARD_TEXT - 1).collect();
        clipped.push('…');
        let mut shown: Vec<String> = many[..DASHBOARD_PATHS].to_vec();
        shown[0] = clipped;
        assert_eq!(
            page,
            serde_json::json!({"version": 2, "next": 48, "events": [
                {"seq": 41, "type": "session_prompted", "session_id": "s1", "at_ms": 5,
                 "paths": [], "more_paths": 0},
                {"seq": 42, "type": "message_sent", "session_id": "s1", "workspace_id": "work",
                 "at_ms": 6, "paths": ["a.rs"], "more_paths": 0, "message_id": "m1"},
                {"seq": 43, "type": "remote_published", "workspace_id": "work",
                 "paths": [], "more_paths": 0},
                {"seq": 44, "type": "intent_set", "session_id": "s1", "workspace_id": "work",
                 "paths": ["b.rs"], "more_paths": 0},
                {"seq": 45, "type": "lease_granted", "session_id": "s1", "workspace_id": "work",
                 "paths": shown, "more_paths": 2},
                {"seq": 46, "type": "booted", "paths": [], "more_paths": 0},
                {"seq": 47, "type": "write_refused", "session_id": "s2", "workspace_id": "work",
                 "at_ms": 10, "paths": ["b.rs"], "more_paths": 0,
                 "peer_session_id": "s1", "refusal": "stale_base"},
                {"seq": 48, "type": "operation_observed", "session_id": "s2",
                 "workspace_id": "work", "at_ms": 11, "paths": ["b.rs"], "more_paths": 0,
                 "tool": "Edit", "result": "succeeded"},
            ]})
        );
        assert!(!page.to_string().contains("SECRET"), "{page}");
        // An empty page resumes where it was asked from.
        assert_eq!(
            serde_json::to_value(feed_page(46, &[])).unwrap(),
            serde_json::json!({"version": 2, "next": 46, "events": []})
        );
    }

    /// The Live view pairs a message's "Sent" and "Got" cards (issue #794):
    /// a sent row names its sender, not the session it was sent to, and both
    /// rows carry the message ID; an acknowledgement says how it arrived.
    /// The text stays out.
    #[test]
    fn a_message_row_names_its_sender_and_its_id_but_never_its_text() {
        use langspan_core::RecordedEvent;
        let events = [
            serde_json::json!({"type": "message_sent", "at_ms": 6, "message": {
                "message_id": "m1", "workspace_id": "work", "from": "s1",
                "to": {"kind": "session", "session_id": "s2"}, "text": "SECRET-MESSAGE",
                "paths": ["a.rs"]}}),
            serde_json::json!({"type": "message_acknowledged", "workspace_id": "work",
                "message_id": "m1", "session_id": "s2", "via": "briefing", "at_ms": 9}),
            serde_json::json!({"type": "message_sent", "message": {"message_id": "m2",
                "workspace_id": "work", "from": null, "to": {"kind": "everyone"},
                "text": "SECRET-OWNER", "paths": []}}),
        ];
        let recorded: Vec<RecordedEvent> = (events.into_iter().zip(1..))
            .map(|(event, seq)| RecordedEvent {
                seq,
                event: serde_json::from_value(event).unwrap(),
            })
            .collect();
        let page = serde_json::to_value(feed_page(0, &recorded)).unwrap();
        let rows = &page["events"];
        assert_eq!(
            (&rows[0]["session_id"], &rows[0]["message_id"]),
            (&serde_json::json!("s1"), &serde_json::json!("m1"))
        );
        assert_eq!(
            (
                &rows[1]["session_id"],
                &rows[1]["message_id"],
                &rows[1]["via"]
            ),
            (
                &serde_json::json!("s2"),
                &serde_json::json!("m1"),
                &serde_json::json!("briefing")
            )
        );
        // The owner's message has no sending session.
        assert_eq!(rows[2].get("session_id"), None);
        assert!(!page.to_string().contains("SECRET"), "{page}");
    }

    #[test]
    fn the_event_feed_query_is_bounded_and_says_the_range() {
        assert_eq!(feed_query(""), Ok((0, 100)));
        assert_eq!(feed_query("t=x&after=7&limit=1000"), Ok((7, 1000)));
        for bad in ["after=-1", "after=x", "limit=0", "limit=1001", "limit="] {
            let error = feed_query(bad).unwrap_err();
            assert!(error.contains("between"), "{bad}: {error}");
        }
    }

    #[test]
    fn non_loopback_addresses_need_the_owners_say_so() {
        assert!(!check_listen("127.0.0.1:1".parse().unwrap(), false).unwrap());
        assert!(!check_listen("[::1]:1".parse().unwrap(), false).unwrap());
        assert!(check_listen("0.0.0.0:1".parse().unwrap(), false).is_err());
        assert!(check_listen("[::ffff:127.0.0.1]:1".parse().unwrap(), false).is_err());
        assert!(check_listen("0.0.0.0:1".parse().unwrap(), true).unwrap());
    }
}
