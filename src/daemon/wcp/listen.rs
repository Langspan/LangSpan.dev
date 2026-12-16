use super::super::connection::{self, Context};
use super::super::endpoint::{EndpointReader, EndpointWriter};
use super::super::subscriptions::QUEUE_FRAMES;
use super::dispatch::{self, Body};
use crate::protocol::{MAX_FRAME_BYTES, wcp};
use serde_json::Value;
use std::{collections::VecDeque, path::Path, time::Duration};
use tokio::{
    io::{
        AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt,
        BufReader,
    },
    sync::{OwnedSemaphorePermit, mpsc},
    task::JoinHandle,
    time::timeout,
};

fn frame_queue<T>() -> (mpsc::Sender<T>, mpsc::Receiver<T>) {
    mpsc::channel(QUEUE_FRAMES)
}

pub(in crate::daemon) async fn serve_socket(
    reader: BufReader<EndpointReader>,
    mut writer: EndpointWriter,
    permit: OwnedSemaphorePermit,
    first: Vec<u8>,
    context: &Context,
) {
    let (tx, mut rx) = frame_queue::<Vec<u8>>();
    let reader = tokio::spawn(async move {
        let mut reader = reader;
        let mut pending = Some(first);
        loop {
            let read = if let Some(line) = pending.take() {
                Ok(Some(line))
            } else {
                connection::read_line(&mut reader).await
            };
            let Ok(Some(line)) = read else {
                break;
            };
            if tx.send(line).await.is_err() {
                break;
            }
        }
    });
    let mut conn = Socket {
        request_permit: Some(permit),
        held: None,
        cursor: None,
        io_ms: context.config.io_timeout_ms,
    };
    let mut ticks = tokio::time::interval(Duration::from_millis(50));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            biased;
            incoming = rx.recv() => {
                let Some(line) = incoming else { break };
                context.activity.touch();
                if !conn.accept(&mut writer, &line, context).await {
                    break;
                }
            }
            _ = ticks.tick(), if conn.cursor.is_some() => {
                let Some(cursor) = conn.cursor.as_mut() else { break };
                if !emit_events(&mut writer, cursor, context, conn.io_ms).await {
                    break;
                }
            }
        }
    }
    reader.abort();
    let _ = reader.await;
    drop(conn.held);
    drop(conn.request_permit);
}

struct Socket {
    request_permit: Option<OwnedSemaphorePermit>,
    held: Option<OwnedSemaphorePermit>,
    cursor: Option<u64>,
    io_ms: u64,
}

impl Socket {
    async fn accept(
        &mut self,
        writer: &mut EndpointWriter,
        line: &[u8],
        context: &Context,
    ) -> bool {
        let mut framed = dispatch::run_frame(context, line).await;
        if self.request_permit.is_some()
            && let Some(follow) = framed.follow.clone()
        {
            match context.held.clone().try_acquire_owned() {
                Ok(permit) => {
                    self.held = Some(permit);
                    self.request_permit.take();
                }
                Err(_) => {
                    if follow.answered {
                        let body = std::mem::replace(&mut framed.body, Body::Silent);
                        framed.body = refuse_follow(body, &follow.id);
                    }
                    framed.follow = None;
                }
            }
        }
        if !self.write_body(writer, &framed.body).await {
            return false;
        }
        if let Some(follow) = framed.follow {
            self.cursor = Some(follow.after);
        }
        self.hold_after_first(context).await
    }

    async fn write_body(&self, writer: &mut EndpointWriter, body: &Body) -> bool {
        match body {
            Body::Silent => true,
            Body::Value(value) => {
                let fitted = wcp::bound_reply(value);
                write_bytes(writer, &wcp::encode_line(&fitted), self.io_ms).await
            }
        }
    }

    async fn hold_after_first(&mut self, context: &Context) -> bool {
        if self.request_permit.is_none() {
            return true;
        }
        match context.held.clone().try_acquire_owned() {
            Ok(permit) => {
                self.held = Some(permit);
                self.request_permit.take();
                true
            }
            Err(_) => false,
        }
    }
}

fn refuse_follow(body: Body, id: &Value) -> Body {
    let err = wcp::budget_exceeded(id, wcp::SUBSCRIPTIONS_FULL_SUMMARY);
    match body {
        Body::Silent => Body::Value(err),
        Body::Value(Value::Array(mut items)) => {
            if let Some(slot) = items.iter_mut().find(|item| item.get("id") == Some(id)) {
                *slot = err;
            }
            Body::Value(Value::Array(items))
        }
        Body::Value(value) if value.get("id") == Some(id) => Body::Value(err),
        Body::Value(value) => Body::Value(value),
    }
}

async fn emit_events(
    writer: &mut EndpointWriter,
    cursor: &mut u64,
    context: &Context,
    io_ms: u64,
) -> bool {
    let after = *cursor;
    let path = context.directory.join("state.sqlite3");
    let read = tokio::task::spawn_blocking(move || {
        let reader = crate::store::EventReader::open(&path).ok()?;
        reader.after(after, 64).ok()
    })
    .await;
    let Ok(Some(events)) = read else {
        return true;
    };
    for committed in events {
        *cursor = committed.seq;
        let note = wcp::event_notification(committed.seq, &committed.event);
        if !write_bytes(writer, &wcp::encode_line(&note), io_ms).await {
            return false;
        }
    }
    context.activity.touch();
    true
}

async fn write_bytes(writer: &mut EndpointWriter, bytes: &[u8], io_ms: u64) -> bool {
    timeout(Duration::from_millis(io_ms), writer.write_all(bytes))
        .await
        .is_ok_and(|result| result.is_ok())
}

#[cfg(unix)]
type Stream = tokio::net::UnixStream;
#[cfg(windows)]
type Stream = tokio::net::windows::named_pipe::NamedPipeClient;

enum ConnectFail {
    OwnerOnly,
    Down,
}

impl ConnectFail {
    fn summary(self) -> &'static str {
        match self {
            ConnectFail::OwnerOnly => wcp::OWNER_ONLY_SUMMARY,
            ConnectFail::Down => "The coordinator is not accepting connections.",
        }
    }
}

pub(super) async fn stdio<R, W>(state: &Path, input: R, output: W) -> Result<(), crate::Error>
where
    R: AsyncBufRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    proxy(state, input, output).await
}

async fn connect(state: &Path) -> Result<Stream, ConnectFail> {
    if let Err(error) = crate::fs::local::check_endpoint(state) {
        return Err(if error.to_string().contains("owner-only") {
            ConnectFail::OwnerOnly
        } else {
            ConnectFail::Down
        });
    }
    #[cfg(unix)]
    {
        match tokio::net::UnixStream::connect(state.join("daemon.sock")).await {
            Ok(stream) => Ok(stream),
            Err(_) => Err(ConnectFail::Down),
        }
    }
    #[cfg(windows)]
    {
        let name = match crate::fs::local::pipe_name(state) {
            Ok(name) => name,
            Err(_) => return Err(ConnectFail::Down),
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        match langspan_windows::connect_pipe_async(&name, deadline).await {
            Ok(stream) => Ok(stream),
            Err(_) => Err(ConnectFail::Down),
        }
    }
}

async fn proxy<R, W>(state: &Path, input: R, mut output: W) -> Result<(), crate::Error>
where
    R: AsyncBufRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (out_tx, mut out_rx) = frame_queue::<Vec<u8>>();
    let writer = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            output.write_all(&frame).await?;
            output.flush().await?;
        }
        Ok::<(), crate::Error>(())
    });
    let (stdin_task, mut stdin) = spawn_stdin(input);
    let mut link = None;
    let mut seq = Sequencer::new(out_tx, QUEUE_FRAMES);
    let mut stdin_open = true;
    let mut failed = None;
    while failed.is_none() && (stdin_open || link.is_some()) {
        tokio::select! {
            biased;
            incoming = recv_link(&mut link), if link.is_some() => {
                match incoming {
                    Some(line) => {
                        seq.on_daemon(line).await;
                        if !stdin_open && !seq.has_need() {
                            close_link(&mut link).await;
                        }
                    }
                    None => {
                        seq.finish_pending().await;
                        close_link(&mut link).await;
                    }
                }
            }
            incoming = stdin.recv(), if stdin_open && seq.has_room() => {
                match incoming {
                    None => {
                        stdin_open = false;
                        on_stdin_end(&mut link, &mut seq).await;
                    }
                    Some(Err(error)) => failed = Some(error),
                    Some(Ok(line)) => {
                        let _ = on_line(state, &mut link, &mut seq, &line).await;
                    }
                }
            }
        }
    }
    stdin_task.abort();
    let _ = stdin_task.await;
    close_link(&mut link).await;
    drop(seq);
    match failed {
        Some(error) => finish(writer, Err(error)).await,
        None => finish(writer, Ok(())).await,
    }
}

async fn finish(
    writer: JoinHandle<Result<(), crate::Error>>,
    result: Result<(), crate::Error>,
) -> Result<(), crate::Error> {
    result?;
    match writer.await {
        Ok(result) => result,
        Err(error) => Err(error.into()),
    }
}

fn open_link(stream: Stream) -> Link {
    let (read, write) = tokio::io::split(stream);
    let (reader, rx) = spawn_reader(read);
    Link { write, reader, rx }
}

struct Link {
    write: tokio::io::WriteHalf<Stream>,
    reader: JoinHandle<()>,
    rx: mpsc::Receiver<Vec<u8>>,
}

async fn recv_link(link: &mut Option<Link>) -> Option<Vec<u8>> {
    match link {
        Some(link) => link.rx.recv().await,
        None => std::future::pending().await,
    }
}

async fn close_link(link: &mut Option<Link>) {
    if let Some(link) = link.take() {
        link.reader.abort();
        let _ = link.reader.await;
    }
}

async fn settle_link(link: &mut Option<Link>, seq: &mut Sequencer) {
    if let Some(mut link) = link.take() {
        while let Ok(frame) = link.rx.try_recv() {
            seq.on_daemon(frame).await;
        }
        link.reader.abort();
        let _ = link.reader.await;
        while let Ok(frame) = link.rx.try_recv() {
            seq.on_daemon(frame).await;
        }
    }
    seq.finish_pending().await;
}

fn keep_reading_after_stdin_eof(has_need: bool) -> bool {
    has_need
}

async fn on_stdin_end(link: &mut Option<Link>, seq: &mut Sequencer) {
    if !keep_reading_after_stdin_eof(seq.has_need()) {
        close_link(link).await;
        return;
    }
    #[cfg(unix)]
    if let Some(link) = link.as_mut() {
        let _ = link.write.shutdown().await;
    }
}

async fn on_line(
    state: &Path,
    link: &mut Option<Link>,
    seq: &mut Sequencer,
    line: &[u8],
) -> Result<(), ()> {
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok(());
    }
    let Ok(value) = serde_json::from_slice::<Value>(line) else {
        seq.push_local(wcp::encode_line(&wcp::parse_error())).await;
        return Ok(());
    };
    if !wcp::is_wcp_value(&value) {
        seq.push_local(wcp::encode_line(&wcp::invalid_request()))
            .await;
        return Ok(());
    }
    let (batch, actions) = wcp::plan_frame(&value);
    if let Some(refusal) = wcp::reply_budget_refusal(batch, &actions) {
        seq.push_local(wcp::encode_line(&refusal)).await;
        return Ok(());
    }
    let ids = wcp::planned_reply_ids(&actions);
    if link.is_none() {
        match connect(state).await {
            Ok(stream) => *link = Some(open_link(stream)),
            Err(reason) => {
                if !ids.is_empty() {
                    seq.push_local(wcp::unavailable_line(&ids, reason.summary(), batch))
                        .await;
                }
                return Ok(());
            }
        }
    }
    let failed = {
        let Some(open) = link.as_mut() else {
            return Ok(());
        };
        open.write.write_all(line).await.is_err() || open.write.flush().await.is_err()
    };
    if failed {
        seq.push_need(ids, batch);
        settle_link(link, seq).await;
        return Err(());
    }
    seq.push_need(ids, batch);
    Ok(())
}

struct Sequencer {
    queue: VecDeque<Slot>,
    output: mpsc::Sender<Vec<u8>>,
    limit: usize,
}

enum Slot {
    Local(Vec<u8>),
    Need { ids: Vec<Value>, batch: bool },
}

impl Sequencer {
    fn new(output: mpsc::Sender<Vec<u8>>, limit: usize) -> Self {
        Self {
            queue: VecDeque::new(),
            output,
            limit,
        }
    }

    fn has_room(&self) -> bool {
        self.queue.len() < self.limit
    }
    async fn emit(&self, bytes: Vec<u8>) {
        let _ = self.output.send(bytes).await;
    }

    async fn flush_locals(&mut self) {
        while matches!(self.queue.front(), Some(Slot::Local(_))) {
            if let Some(Slot::Local(bytes)) = self.queue.pop_front() {
                self.emit(bytes).await;
            }
        }
    }

    async fn push_local(&mut self, bytes: Vec<u8>) {
        self.queue.push_back(Slot::Local(bytes));
        self.flush_locals().await;
    }

    fn push_need(&mut self, ids: Vec<Value>, batch: bool) {
        if !ids.is_empty() {
            self.queue.push_back(Slot::Need { ids, batch });
        }
    }

    fn has_need(&self) -> bool {
        self.queue
            .iter()
            .any(|slot| matches!(slot, Slot::Need { .. }))
    }

    async fn on_daemon(&mut self, bytes: Vec<u8>) {
        if wcp::is_server_notification(&bytes) {
            self.flush_locals().await;
            self.emit(bytes).await;
            return;
        }
        self.flush_locals().await;
        if matches!(self.queue.front(), Some(Slot::Need { .. })) {
            self.queue.pop_front();
            self.emit(bytes).await;
            self.flush_locals().await;
        } else {
            self.emit(bytes).await;
        }
    }

    async fn finish_pending(&mut self) {
        while let Some(slot) = self.queue.pop_front() {
            match slot {
                Slot::Local(bytes) => self.emit(bytes).await,
                Slot::Need { ids, batch } => self.emit(wcp::lost_line(&ids, batch)).await,
            }
        }
    }
}

fn spawn_stdin<R>(
    input: R,
) -> (
    JoinHandle<()>,
    mpsc::Receiver<Result<Vec<u8>, crate::Error>>,
)
where
    R: AsyncBufRead + Unpin + Send + 'static,
{
    let (tx, rx) = frame_queue();
    let task = tokio::spawn(async move {
        let mut input = input;
        loop {
            match read_chunk(&mut input).await {
                Ok(None) => break,
                Ok(Some(line)) => {
                    if tx.send(Ok(line)).await.is_err() {
                        break;
                    }
                }
                Err(error) => {
                    let _ = tx.send(Err(error)).await;
                    break;
                }
            }
        }
    });
    (task, rx)
}

fn spawn_reader<R>(read: R) -> (JoinHandle<()>, mpsc::Receiver<Vec<u8>>)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let (tx, rx) = frame_queue();
    let reader = tokio::spawn(async move {
        let mut reader = BufReader::new(read);
        while let Ok(Some(line)) = read_chunk(&mut reader).await {
            if tx.send(line).await.is_err() {
                break;
            }
        }
    });
    (reader, rx)
}

async fn read_chunk<R>(input: &mut R) -> Result<Option<Vec<u8>>, crate::Error>
where
    R: AsyncBufRead + Unpin,
{
    let mut line = Vec::new();
    let read = (&mut *input)
        .take((MAX_FRAME_BYTES as u64) + 1)
        .read_until(b'\n', &mut line)
        .await?;
    if read == 0 {
        return Ok(None);
    }
    if line.len() > MAX_FRAME_BYTES || line.last() != Some(&b'\n') {
        return Err("expected a newline-terminated WCP frame of at most 64 KiB".into());
    }
    Ok(Some(line))
}

#[cfg(test)]
mod tests {
    use super::QUEUE_FRAMES;

    #[test]
    fn a_full_frame_queue_refuses_another_frame() {
        let (tx, _rx) = super::frame_queue::<Vec<u8>>();
        for _ in 0..QUEUE_FRAMES {
            assert!(tx.try_send(Vec::new()).is_ok());
        }
        assert!(tx.try_send(Vec::new()).is_err());
    }

    #[test]
    fn stdin_eof_keeps_reading_while_a_reply_is_outstanding() {
        assert!(super::keep_reading_after_stdin_eof(true));
        assert!(!super::keep_reading_after_stdin_eof(false));
    }

    #[tokio::test]
    async fn sequencer_bounds_pending_slots_at_queue_frames() {
        let (tx, mut rx) = super::frame_queue::<Vec<u8>>();
        let mut seq = super::Sequencer::new(tx, QUEUE_FRAMES);
        assert!(seq.has_room());
        seq.push_need(vec![serde_json::json!(1)], false);
        for index in 1..QUEUE_FRAMES {
            assert!(seq.has_room(), "stopped early at {index}");
            seq.push_local(format!("{index}\n").into_bytes()).await;
        }
        assert!(!seq.has_room());
        seq.on_daemon(b"reply\n".to_vec()).await;
        assert!(seq.has_room());
        assert_eq!(rx.recv().await.unwrap(), b"reply\n");
        for index in 1..QUEUE_FRAMES {
            assert_eq!(rx.recv().await.unwrap(), format!("{index}\n").into_bytes());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn proxy_backpressures_stdin_and_drains_daemon_replies_when_sequencer_is_full() {
        use std::os::unix::fs::PermissionsExt;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let state =
            std::path::PathBuf::from(format!("/tmp/ls-wcp-bp-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&state).unwrap();
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
        let sock_path = state.join("daemon.sock");
        let listener = tokio::net::UnixListener::bind(&sock_path).unwrap();
        std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        let (saw_req_tx, saw_req_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let daemon = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.split();
            let mut reader = BufReader::new(read);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let _ = saw_req_tx.send(());
            let _ = release_rx.await;
            let reply = r#"{"jsonrpc":"2.0","id":1,"result":{"structured":{},"summary":"ok","door":"two-way"}}"#;
            write
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
            write.flush().await.unwrap();
        });

        let (mut stdin_writer, stdin_reader) = tokio::io::duplex(256);
        let (stdout_writer, stdout_reader) = tokio::io::duplex(65_536);
        let proxy_state = state.clone();
        let proxy_task = tokio::spawn(async move {
            super::proxy(&proxy_state, BufReader::new(stdin_reader), stdout_writer).await
        });

        let stdout_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout_reader);
            let mut lines = Vec::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).await.unwrap() == 0 {
                    break;
                }
                lines.push(line);
            }
            lines
        });

        stdin_writer
            .write_all(
                b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"sessions/list\",\"params\":{}}\n",
            )
            .await
            .unwrap();
        stdin_writer.flush().await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), saw_req_rx)
            .await
            .unwrap()
            .unwrap();

        let local_count = QUEUE_FRAMES * 2 + 128;
        let bad_line = format!("{{bad-{}\n", "x".repeat(48));
        let mut feeder = tokio::spawn(async move {
            for _ in 0..local_count {
                stdin_writer.write_all(bad_line.as_bytes()).await.unwrap();
            }
            stdin_writer.flush().await.unwrap();
            drop(stdin_writer);
        });

        let stalled = tokio::time::timeout(std::time::Duration::from_millis(200), &mut feeder)
            .await
            .is_err();
        assert!(
            stalled,
            "stdin was not backpressured while sequencer was full behind a pending daemon reply"
        );

        let _ = release_tx.send(());
        tokio::time::timeout(std::time::Duration::from_secs(5), feeder)
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), proxy_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        daemon.await.unwrap();
        let lines = tokio::time::timeout(std::time::Duration::from_secs(5), stdout_task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(lines.len(), local_count + 1);
        let first: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
        assert_eq!(first["id"], serde_json::json!(1));
        for line in &lines[1..] {
            let parsed: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(parsed["error"]["code"], serde_json::json!(-32700));
        }
        let _ = std::fs::remove_dir_all(&state);
    }

    #[tokio::test]
    async fn malformed_stdio_json_matches_the_typed_parse_error() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let (mut stdin_writer, stdin_reader) = tokio::io::duplex(1024);
        let (stdout_writer, stdout_reader) = tokio::io::duplex(8192);
        let proxy = tokio::spawn(async move {
            super::proxy(
                std::path::Path::new("unused-wcp-state"),
                BufReader::new(stdin_reader),
                stdout_writer,
            )
            .await
        });
        let reader = tokio::spawn(async move {
            let mut lines = Vec::new();
            let mut reader = BufReader::new(stdout_reader);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).await.unwrap() == 0 {
                    break;
                }
                lines.push(line);
            }
            lines
        });
        stdin_writer.write_all(b"{not-json\n").await.unwrap();
        drop(stdin_writer);
        tokio::time::timeout(std::time::Duration::from_secs(5), proxy)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let lines = tokio::time::timeout(std::time::Duration::from_secs(5), reader)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let got: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
        let expected = serde_json::to_value(langspan_core::wcp::failure(
            langspan_core::wcp::Id::<serde_json::Number>::Null,
            langspan_core::wcp::ErrorKind::Parse,
        ))
        .unwrap();
        assert_eq!(got, expected);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropped_stdio_connection_matches_the_typed_internal_error() {
        use std::os::unix::fs::PermissionsExt;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let state =
            std::path::PathBuf::from(format!("/tmp/ls-wcp-loss-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&state).unwrap();
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
        let listener = tokio::net::UnixListener::bind(state.join("daemon.sock")).unwrap();
        std::fs::set_permissions(
            state.join("daemon.sock"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let daemon = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            drop(reader);
        });

        let (mut stdin_writer, stdin_reader) = tokio::io::duplex(1024);
        let (stdout_writer, stdout_reader) = tokio::io::duplex(8192);
        let proxy_state = state.clone();
        let proxy = tokio::spawn(async move {
            super::proxy(&proxy_state, BufReader::new(stdin_reader), stdout_writer).await
        });
        let reader = tokio::spawn(async move {
            let mut lines = Vec::new();
            let mut reader = BufReader::new(stdout_reader);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).await.unwrap() == 0 {
                    break;
                }
                lines.push(line);
            }
            lines
        });
        stdin_writer
            .write_all(
                b"{\"jsonrpc\":\"2.0\",\"id\":\"lost\",\"method\":\"sessions/list\",\"params\":{}}\n",
            )
            .await
            .unwrap();
        stdin_writer.flush().await.unwrap();
        drop(stdin_writer);
        tokio::time::timeout(std::time::Duration::from_secs(5), proxy)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        daemon.await.unwrap();
        let lines = tokio::time::timeout(std::time::Duration::from_secs(5), reader)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let got: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
        let expected = serde_json::to_value(langspan_core::wcp::failure(
            langspan_core::wcp::Id::<serde_json::Number>::Text("lost".into()),
            langspan_core::wcp::ErrorKind::Internal,
        ))
        .unwrap();
        assert_eq!(got, expected);
        let _ = std::fs::remove_dir_all(&state);
    }
}
