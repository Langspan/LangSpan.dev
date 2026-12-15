use super::super::connection::{self, Context};
use super::super::endpoint::{EndpointReader, EndpointWriter};
use super::dispatch::{self, Body};
use crate::protocol::{MAX_FRAME_BYTES, wcp};
use serde_json::Value;
use std::{collections::VecDeque, path::Path, time::Duration};
use tokio::{
    io::{
        AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt,
        BufReader,
    },
    sync::{OwnedSemaphorePermit, mpsc::UnboundedReceiver, mpsc::unbounded_channel},
    time::timeout,
};

pub(in crate::daemon) async fn serve_socket(
    reader: BufReader<EndpointReader>,
    mut writer: EndpointWriter,
    permit: OwnedSemaphorePermit,
    first: Vec<u8>,
    context: &Context,
) {
    let (tx, mut rx) = unbounded_channel();
    tokio::spawn(async move {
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
            if tx.send(line).is_err() {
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
        let framed = dispatch::run_frame(context, line).await;
        if self.request_permit.is_some()
            && let Some(follow) = framed.follow.as_ref()
        {
            let id = follow.id.clone();
            match context.held.clone().try_acquire_owned() {
                Ok(permit) => {
                    self.held = Some(permit);
                    self.request_permit.take();
                }
                Err(_) => {
                    let err = wcp::budget_exceeded(
                        &id,
                        "the coordinator holds 64 open connections already; close one, or read events with notifications/poll",
                    );
                    let _ = write_bytes(writer, &wcp::encode_line(&err), self.io_ms).await;
                    return false;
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
            Body::Value(value) => write_bytes(writer, &wcp::encode_line(value), self.io_ms).await,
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

pub(super) async fn stdio<R, W>(state: &Path, input: R, output: W) -> Result<(), crate::Error>
where
    R: AsyncBufRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let stream = connect(state).await.ok();
    proxy(input, output, stream).await
}

async fn connect(state: &Path) -> Result<Stream, ()> {
    #[cfg(unix)]
    {
        tokio::net::UnixStream::connect(state.join("daemon.sock"))
            .await
            .map_err(|_| ())
    }
    #[cfg(windows)]
    {
        let name = crate::fs::local::pipe_name(state).map_err(|_| ())?;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        langspan_windows::connect_pipe_async(&name, deadline)
            .await
            .map_err(|_| ())
    }
}

async fn proxy<R, W>(input: R, mut output: W, stream: Option<Stream>) -> Result<(), crate::Error>
where
    R: AsyncBufRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (out_tx, mut out_rx) = unbounded_channel::<Vec<u8>>();
    let writer = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            output.write_all(&frame).await?;
            output.flush().await?;
        }
        Ok::<(), crate::Error>(())
    });
    let mut stdin = spawn_stdin(input);
    let mut link = open_link(stream);
    let mut seq = Sequencer {
        queue: VecDeque::new(),
        output: out_tx.clone(),
    };
    let mut stdin_open = true;
    let mut daemon_open = link.is_some();
    let mut failed: Option<crate::Error> = None;
    while failed.is_none() && (stdin_open || daemon_open) {
        tokio::select! {
            biased;
            incoming = stdin.recv(), if stdin_open => {
                match incoming {
                    None => {
                        stdin_open = false;
                        shutdown_link(&mut link).await;
                    }
                    Some(Err(error)) => failed = Some(error),
                    Some(Ok(line)) => {
                        if on_line(&mut link, &mut seq, &line).await.is_err() {
                            daemon_open = false;
                        }
                    }
                }
            }
            incoming = recv_link(&mut link), if daemon_open => {
                match incoming {
                    Some(line) => seq.on_daemon(line),
                    None => {
                        daemon_open = false;
                        seq.finish_pending();
                    }
                }
            }
        }
    }
    drop(seq);
    drop(out_tx);
    drop(link);
    match failed {
        Some(error) => finish(writer, Err(error)).await,
        None => finish(writer, Ok(())).await,
    }
}

async fn finish(
    writer: tokio::task::JoinHandle<Result<(), crate::Error>>,
    result: Result<(), crate::Error>,
) -> Result<(), crate::Error> {
    result?;
    match writer.await {
        Ok(result) => result,
        Err(error) => Err(error.into()),
    }
}

fn open_link(stream: Option<Stream>) -> Option<Link> {
    let stream = stream?;
    let (read, write) = tokio::io::split(stream);
    Some(Link {
        write,
        rx: spawn_reader(read),
    })
}

struct Link {
    write: tokio::io::WriteHalf<Stream>,
    rx: UnboundedReceiver<Vec<u8>>,
}

async fn recv_link(link: &mut Option<Link>) -> Option<Vec<u8>> {
    match link {
        Some(link) => link.rx.recv().await,
        None => std::future::pending().await,
    }
}

async fn shutdown_link(link: &mut Option<Link>) {
    if let Some(link) = link {
        let _ = link.write.shutdown().await;
    }
}

async fn on_line(link: &mut Option<Link>, seq: &mut Sequencer, line: &[u8]) -> Result<(), ()> {
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok(());
    }
    let Ok(value) = serde_json::from_slice::<Value>(line) else {
        seq.push_local(wcp::encode_line(&wcp::parse_error()));
        return Ok(());
    };
    if link.is_none() {
        seq.push_local(wcp::encode_line(&wcp::coordinator_lost(&usable_id(&value))));
        return Ok(());
    }
    if !wcp::is_wcp_value(&value) {
        seq.push_local(wcp::encode_line(&wcp::invalid_request()));
        return Ok(());
    }
    let Some(link) = link.as_mut() else {
        return Ok(());
    };
    if link.write.write_all(line).await.is_err() || link.write.flush().await.is_err() {
        seq.push_local(wcp::encode_line(&wcp::coordinator_lost(&usable_id(&value))));
        return Err(());
    }
    if wcp::expects_reply(line) {
        seq.push_need();
    }
    Ok(())
}

fn usable_id(value: &Value) -> Value {
    match value.get("id") {
        Some(id @ (Value::Null | Value::String(_) | Value::Number(_))) => id.clone(),
        _ => Value::Null,
    }
}

struct Sequencer {
    queue: VecDeque<Slot>,
    output: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
}

enum Slot {
    Local(Vec<u8>),
    Need,
}

impl Sequencer {
    fn emit(&self, bytes: Vec<u8>) {
        let _ = self.output.send(bytes);
    }

    fn flush_locals(&mut self) {
        while matches!(self.queue.front(), Some(Slot::Local(_))) {
            if let Some(Slot::Local(bytes)) = self.queue.pop_front() {
                self.emit(bytes);
            }
        }
    }

    fn push_local(&mut self, bytes: Vec<u8>) {
        self.queue.push_back(Slot::Local(bytes));
        self.flush_locals();
    }

    fn push_need(&mut self) {
        self.queue.push_back(Slot::Need);
    }

    fn on_daemon(&mut self, bytes: Vec<u8>) {
        if wcp::is_server_notification(&bytes) {
            self.flush_locals();
            self.emit(bytes);
            return;
        }
        self.flush_locals();
        if matches!(self.queue.front(), Some(Slot::Need)) {
            self.queue.pop_front();
            self.emit(bytes);
            self.flush_locals();
        } else {
            self.emit(bytes);
        }
    }

    fn finish_pending(&mut self) {
        while let Some(slot) = self.queue.pop_front() {
            match slot {
                Slot::Local(bytes) => self.emit(bytes),
                Slot::Need => self.emit(wcp::encode_line(&wcp::coordinator_lost(&Value::Null))),
            }
        }
    }
}

fn spawn_stdin<R>(input: R) -> UnboundedReceiver<Result<Vec<u8>, crate::Error>>
where
    R: AsyncBufRead + Unpin + Send + 'static,
{
    let (tx, rx) = unbounded_channel();
    tokio::spawn(async move {
        let mut input = input;
        loop {
            match read_chunk(&mut input).await {
                Ok(None) => break,
                Ok(Some(line)) => {
                    if tx.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    let _ = tx.send(Err(error));
                    break;
                }
            }
        }
    });
    rx
}

fn spawn_reader<R>(read: R) -> UnboundedReceiver<Vec<u8>>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let (tx, rx) = unbounded_channel();
    tokio::spawn(async move {
        let mut reader = BufReader::new(read);
        while let Ok(Some(line)) = read_chunk(&mut reader).await {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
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
