//! A JSON log record is never torn by another writer (issues #1381 and
//! #1382). Compiled into the library's tests from `src/text/log_line.rs`, as
//! the writer is private to the crate.

use super::*;
use crate::fs::core_scratch;
use proptest::prelude::*;

/// What each `write` call carried, as an unbuffered stderr would send it.
#[derive(Default)]
struct Calls(Vec<Vec<u8>>);

impl Write for Calls {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.push(bytes.to_vec());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<String>().prop_map(Value::from),
        "[a-z\\n\"\\\\]{0,300}".prop_map(Value::from),
    ];
    leaf.prop_recursive(3, 24, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
            prop::collection::btree_map("[a-z]{1,8}", inner, 0..4)
                .prop_map(|fields| Value::Object(fields.into_iter().collect())),
        ]
    })
}

proptest! {
    #![proptest_config(core_scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/core_log_line.txt"
        ),
        128,
    ))]

    /// Two writers' calls interleaved in any order still read back as whole
    /// lines, each writer's in its own order.
    #[test]
    fn interleaved_writers_never_tear_a_record(
        left in prop::collection::vec(json(), 1..5),
        right in prop::collection::vec(json(), 1..5),
        turns in prop::collection::vec(any::<bool>(), 64),
    ) {
        let calls = |records: &[Value], writer: &str| {
            let mut out = Calls::default();
            for record in records {
                let line = serde_json::json!({"writer": writer, "record": record});
                write_json_line(&mut out, &line).unwrap();
            }
            out.0
        };
        let mut writers = [calls(&left, "left"), calls(&right, "right")]
            .map(|calls| calls.into_iter().peekable());
        let mut stream = Vec::new();
        for turn in turns.iter().cycle() {
            let turn = usize::from(*turn);
            if let Some(bytes) = writers[turn].next() {
                stream.extend(bytes);
            } else if writers[1 - turn].peek().is_none() {
                break;
            } else {
                stream.extend(writers[1 - turn].next().unwrap());
            }
        }
        prop_assert_eq!(stream.last(), Some(&b'\n'));
        stream.pop();
        let mut read = [Vec::new(), Vec::new()];
        for line in stream.split(|byte| *byte == b'\n') {
            let line: Value = serde_json::from_slice(line)
                .map_err(|error| TestCaseError::fail(format!("torn line: {error}")))?;
            read[usize::from(line["writer"] == "right")].push(line["record"].clone());
        }
        prop_assert_eq!(read, [left, right]);
    }
}
