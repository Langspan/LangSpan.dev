use serde_json::Value;
use std::io::{self, Write};

/// Writes `value` as one JSON line: the record and its newline go to `out`
/// in a single `write_all`, so a reader never sees part of a record.
pub fn write_json_line(out: &mut impl Write, value: &Value) -> io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    out.write_all(&line)
}

/// Writes `value` as one JSON line to locked stderr. A failed write is
/// ignored: stderr is where it would be reported, and a log line must never
/// stop the work it describes, as `eprintln!`'s panic would.
pub fn log_json(value: &Value) {
    let _ = write_json_line(&mut io::stderr().lock(), value);
}

fn write_text_line(out: &mut impl Write, text: &str) -> io::Result<()> {
    let mut line = Vec::with_capacity(text.len() + 1);
    line.extend_from_slice(text.as_bytes());
    line.push(b'\n');
    out.write_all(&line)
}

/// Writes `text` and a newline to locked stderr in one write, ignoring a
/// failure as `log_json` does: for a person's line in a file that logs JSON.
pub fn log_text(text: &str) {
    let _ = write_text_line(&mut io::stderr().lock(), text);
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
    use super::{write_json_line, write_text_line};
    use serde_json::json;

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
    fn write_text_line_writes_the_text_and_its_newline_in_one_write() {
        let text = format!("langspan: {}", "a person's line ".repeat(20));
        let mut recorder = WriteRecorder::default();
        write_text_line(&mut recorder, &text).unwrap();
        assert_eq!(recorder.calls, 1);
        assert_eq!(recorder.writes, vec![format!("{text}\n").into_bytes()]);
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
}
