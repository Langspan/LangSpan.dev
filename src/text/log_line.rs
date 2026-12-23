use serde_json::Value;
use std::fmt::Display;
use std::io::{self, Write};

static STAMP: std::sync::OnceLock<fn() -> String> = std::sync::OnceLock::new();

/// From now on, each JSON record this process logs starts with `at`, the
/// time `now` gives. The coordinator asks, since its standard error is its
/// log file.
pub(crate) fn stamp_records(now: fn() -> String) {
    let _ = STAMP.set(now);
}

pub(crate) fn write_json_line(out: &mut impl Write, value: &Value) -> io::Result<()> {
    let mut line = match value {
        Value::Object(fields) if let Some(now) = STAMP.get() => {
            let mut stamped = serde_json::Map::with_capacity(fields.len() + 1);
            stamped.insert("at".into(), now().into());
            stamped.extend(
                fields
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone())),
            );
            serde_json::to_vec(&stamped)?
        }
        value => serde_json::to_vec(value)?,
    };
    line.push(b'\n');
    out.write_all(&line)
}

pub(crate) fn log_json(value: &Value) {
    #[cfg(test)]
    LOGGED.with(|logged| logged.borrow_mut().push(value.clone()));
    let _ = write_json_line(&mut io::stderr().lock(), value);
}

#[cfg(test)]
thread_local! {
    /// The records this thread logged, for tests of a warning.
    static LOGGED: std::cell::RefCell<Vec<Value>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The records this thread logged since the last call.
#[cfg(test)]
pub(crate) fn logged() -> Vec<Value> {
    LOGGED.with(|logged| logged.take())
}

/// Writes `line`'s text and its newline to `out` in one write per line. A
/// reader gets the line whole when `out` is a file opened in append mode, or a
/// pipe and the line is no longer than its atomic-write size (512 bytes on
/// macOS, 4096 on Linux). The binary's one way to log: a `serde_json::Value`
/// record, which displays as compact JSON, or a person's plain text.
pub fn write_log_line(out: &mut impl Write, line: &dyn Display) -> io::Result<()> {
    let mut text = line.to_string();
    text.push('\n');
    out.write_all(text.as_bytes())
}

pub(crate) fn log_text(text: &str) {
    let _ = write_log_line(&mut io::stderr().lock(), &text);
}

#[cfg(test)]
pub(crate) mod recorder {
    use std::io::{self, Write};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    pub(crate) struct WriteRecorder {
        pub(crate) writes: Vec<Vec<u8>>,
        pub(crate) calls: usize,
    }

    impl Write for WriteRecorder {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.calls += 1;
            self.writes.push(buf.to_vec());
            Ok(buf.len())
        }

        fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
            self.calls += 1;
            self.writes.push(buf.to_vec());
            Ok(())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl WriteRecorder {
        pub(crate) fn single_line(&self) -> serde_json::Value {
            assert_eq!(
                self.calls,
                1,
                "one record took {} writes: {:?}",
                self.calls,
                self.lines()
            );
            assert_eq!(self.writes.len(), 1);
            let line = &self.writes[0];
            assert_eq!(line.iter().filter(|b| **b == b'\n').count(), 1);
            assert!(line.ends_with(b"\n"));
            serde_json::from_slice(line).unwrap()
        }

        fn lines(&self) -> Vec<String> {
            self.writes
                .iter()
                .map(|w| String::from_utf8_lossy(w).into_owned())
                .collect()
        }
    }

    #[derive(Clone, Default)]
    pub(crate) struct SharedRecorder(pub(crate) Arc<Mutex<Vec<Vec<u8>>>>);

    impl Write for SharedRecorder {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().push(buf.to_vec());
            Ok(buf.len())
        }

        fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
            self.0.lock().unwrap().push(buf.to_vec());
            Ok(())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::recorder::{SharedRecorder, WriteRecorder};
    use super::{write_json_line, write_log_line};
    use serde_json::json;

    struct RemovedOnDrop(std::path::PathBuf);

    impl Drop for RemovedOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn write_json_line_writes_each_record_and_its_newline_in_one_write() {
        let small = json!({"level":"info","event":"push_listening"});
        let mut recorder = WriteRecorder::default();
        write_json_line(&mut recorder, &small).unwrap();
        assert_eq!(recorder.single_line(), small);
        assert_eq!(
            recorder.writes[0],
            b"{\"level\":\"info\",\"event\":\"push_listening\"}\n"
        );

        let detail =
            "refused to delete refs/heads/langspan/peers/4cd15d75f6dde20779806d27d9775866; "
                .repeat(40);
        let large = json!({
            "level": "warn",
            "event": "remote_unavailable",
            "workspace_id": "app",
            "detail": detail,
            "nested": {"paths": ["src/a.rs", "src/b.rs"], "quote": "say \"no\"\n\tthen stop"},
            "retry_in_ms": 0,
        });
        let mut recorder = WriteRecorder::default();
        write_json_line(&mut recorder, &large).unwrap();
        assert!(recorder.writes[0].len() > 3000);
        assert_eq!(recorder.single_line(), large);
    }

    #[test]
    fn write_log_line_writes_text_or_a_record_and_its_newline_in_one_write() {
        let text = format!("langspan: {}", "a person's line ".repeat(20));
        let mut recorder = WriteRecorder::default();
        write_log_line(&mut recorder, &text).unwrap();
        assert_eq!(recorder.calls, 1);
        assert_eq!(recorder.writes, vec![format!("{text}\n").into_bytes()]);

        let record = json!({"level":"warn","event":"x","detail":"say \"no\"\n".repeat(30)});
        let mut by_json = WriteRecorder::default();
        write_json_line(&mut by_json, &record).unwrap();
        let mut by_line = WriteRecorder::default();
        write_log_line(&mut by_line, &record).unwrap();
        assert_eq!(by_line.calls, 1);
        assert_eq!(by_line.writes, by_json.writes);
    }

    #[test]
    fn records_from_many_threads_never_interleave() {
        const THREADS: usize = 8;
        const RECORDS: usize = 50;
        let shared = SharedRecorder::default();
        std::thread::scope(|scope| {
            for thread in 0..THREADS {
                let mut out = shared.clone();
                scope.spawn(move || {
                    for seq in 0..RECORDS {
                        let record = json!({
                            "level": "warn",
                            "event": "load_test",
                            "thread": thread,
                            "seq": seq,
                            "detail": format!("thread {thread} record {seq} ").repeat(12),
                        });
                        write_json_line(&mut out, &record).unwrap();
                    }
                });
            }
        });
        let writes = shared.0.lock().unwrap().clone();
        assert_eq!(
            writes.len(),
            THREADS * RECORDS,
            "each record must be one write"
        );
        for write in &writes {
            assert!(write.ends_with(b"\n"), "a write is not a whole line");
            assert_eq!(write.iter().filter(|b| **b == b'\n').count(), 1);
            let _: serde_json::Value = serde_json::from_slice(write).unwrap();
        }
        let stream: Vec<u8> = writes.concat();
        let mut next = [0usize; THREADS];
        for line in stream
            .split(|b| *b == b'\n')
            .filter(|line| !line.is_empty())
        {
            let record: serde_json::Value = serde_json::from_slice(line).unwrap();
            let thread = record["thread"].as_u64().unwrap() as usize;
            let seq = record["seq"].as_u64().unwrap() as usize;
            assert_eq!(
                seq, next[thread],
                "thread {thread}'s records are out of order"
            );
            assert_eq!(
                record["detail"],
                json!(format!("thread {thread} record {seq} ").repeat(12))
            );
            next[thread] += 1;
        }
        assert_eq!(next, [RECORDS; THREADS]);
    }

    #[test]
    fn records_appended_to_one_file_by_many_threads_read_back_whole() {
        const THREADS: usize = 8;
        const RECORDS: usize = 200;
        let log_file = RemovedOnDrop(
            std::env::temp_dir().join(format!("ls-log-line-append-{}.log", std::process::id())),
        );
        let path = &log_file.0;
        let _ = std::fs::remove_file(path);
        std::thread::scope(|scope| {
            for thread in 0..THREADS {
                scope.spawn(move || {
                    let mut file = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(path)
                        .unwrap();
                    for seq in 0..RECORDS {
                        let record = json!({
                            "level": "warn",
                            "event": "append_test",
                            "thread": thread,
                            "seq": seq,
                            "detail": format!("thread {thread} record {seq} ").repeat(16),
                        });
                        write_json_line(&mut file, &record).unwrap();
                    }
                });
            }
        });
        let log = std::fs::read(path).unwrap();
        assert!(log.ends_with(b"\n"));
        let mut next = [0usize; THREADS];
        for line in log.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
            let record: serde_json::Value = serde_json::from_slice(line)
                .unwrap_or_else(|e| panic!("torn line ({e}): {}", String::from_utf8_lossy(line)));
            let thread = record["thread"].as_u64().unwrap() as usize;
            let seq = record["seq"].as_u64().unwrap() as usize;
            assert_eq!(
                seq, next[thread],
                "thread {thread}'s records are out of order"
            );
            assert_eq!(
                record["detail"],
                json!(format!("thread {thread} record {seq} ").repeat(16))
            );
            next[thread] += 1;
        }
        assert_eq!(next, [RECORDS; THREADS]);
    }

    #[test]
    fn records_written_to_one_pipe_by_many_threads_read_back_whole() {
        const THREADS: usize = 8;
        const RECORDS: usize = 300;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let (mut reader, writer) = std::io::pipe().unwrap();
        let (drained, drain) = std::sync::mpsc::channel();
        let drainer = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let read = std::io::Read::read_to_end(&mut reader, &mut bytes);
            let _ = drained.send(read.map(|_| bytes));
        });
        let (finished, finish) = std::sync::mpsc::channel();
        let writers: Vec<_> = (0..THREADS)
            .map(|thread| {
                let mut out = writer.try_clone().unwrap();
                let finished = finished.clone();
                std::thread::spawn(move || {
                    for seq in 0..RECORDS {
                        let record = json!({
                            "level": "warn",
                            "event": "pipe_test",
                            "thread": thread,
                            "seq": seq,
                            "detail": format!("thread {thread} record {seq} ").repeat(8),
                        });
                        assert!(serde_json::to_vec(&record).unwrap().len() < 512);
                        write_json_line(&mut out, &record).unwrap();
                    }
                    let _ = finished.send(thread);
                })
            })
            .collect();
        drop(finished);
        drop(writer);
        for _ in 0..THREADS {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            finish
                .recv_timeout(left)
                .unwrap_or_else(|e| panic!("a writer did not finish within 30 s: {e}"));
        }
        for handle in writers {
            handle.join().unwrap();
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let stream = drain
            .recv_timeout(left)
            .unwrap_or_else(|e| panic!("the pipe was not drained within 30 s: {e}"))
            .unwrap();
        drainer.join().unwrap();
        let mut next = [0usize; THREADS];
        for line in stream
            .split(|b| *b == b'\n')
            .filter(|line| !line.is_empty())
        {
            let record: serde_json::Value = serde_json::from_slice(line)
                .unwrap_or_else(|e| panic!("torn line ({e}): {}", String::from_utf8_lossy(line)));
            let thread = record["thread"].as_u64().unwrap() as usize;
            let seq = record["seq"].as_u64().unwrap() as usize;
            assert_eq!(
                seq, next[thread],
                "thread {thread}'s records are out of order"
            );
            next[thread] += 1;
        }
        assert_eq!(next, [RECORDS; THREADS]);
    }
}

#[cfg(test)]
#[path = "../../tests/properties/core_log_line.rs"]
mod core_properties;
