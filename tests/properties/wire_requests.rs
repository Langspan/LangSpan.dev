use crate::generators as g;
use langspan::protocol::{Request, encode, read_frame};
use proptest::prelude::*;

const CURRENT: [&str; 9] = [
    include_str!("../../fixtures/admit-whole-file-request-v10.json"),
    include_str!("../../fixtures/adopt-same-task-request-v10.json"),
    include_str!("../../fixtures/brief-remote-messages-request-v10.json"),
    include_str!("../../fixtures/observe-remote-messages-request-v10.json"),
    include_str!("../../fixtures/outline-read-request-v10.json"),
    include_str!("../../fixtures/remote-enable-share-messages-request-v10.json"),
    include_str!("../../fixtures/send-message-now-request-v10.json"),
    include_str!("../../fixtures/send-message-remote-request-v10.json"),
    include_str!("../../fixtures/swarm-rebind-request-v10.json"),
];
const OLDER: [&str; 6] = [
    include_str!("../../fixtures/request-v2.json"),
    include_str!("../../fixtures/admit-regions-request-v3.json"),
    include_str!("../../fixtures/admit-overwrites-request-v3.json"),
    include_str!("../../fixtures/brief-request-v3.json"),
    include_str!("../../fixtures/version-request-v4.json"),
    include_str!("../../fixtures/between-steps-request-v4.json"),
];

fn seeds() -> impl Iterator<Item = &'static str> {
    CURRENT.iter().chain(OLDER.iter()).copied()
}

fn framed(seed: &str) -> Vec<u8> {
    let value: serde_json::Value = serde_json::from_str(seed).expect("a recorded request is JSON");
    let mut bytes = serde_json::to_vec(&value).unwrap();
    bytes.push(b'\n');
    bytes
}

fn round_trips(request: &Request) -> Result<(), TestCaseError> {
    let wire = encode(request).map_err(|e| TestCaseError::fail(format!("encode: {e}")))?;
    let frame = read_frame(wire.as_slice())
        .map_err(|e| TestCaseError::fail(format!("an encoded request is one frame: {e}")))?;
    let back: Request = serde_json::from_slice(&frame)
        .map_err(|e| TestCaseError::fail(format!("an encoded request decodes: {e}")))?;
    prop_assert_eq!(&back, request);
    Ok(())
}

#[test]
fn every_current_recorded_request_decodes_and_round_trips() {
    for seed in CURRENT {
        let request: Request = serde_json::from_slice(&framed(seed)).expect(seed);
        round_trips(&request).expect(seed);
    }
}

#[derive(Debug, Clone)]
enum Damage {
    Flip(prop::sample::Index, u8),
    Cut(prop::sample::Index),
    Insert(prop::sample::Index, Vec<u8>),
    DropNewline,
}

fn damage() -> impl Strategy<Value = Damage> {
    prop_oneof![
        4 => (any::<prop::sample::Index>(), any::<u8>()).prop_map(|(at, b)| Damage::Flip(at, b)),
        2 => any::<prop::sample::Index>().prop_map(Damage::Cut),
        3 => (any::<prop::sample::Index>(), prop::collection::vec(any::<u8>(), 1..24))
            .prop_map(|(at, bytes)| Damage::Insert(at, bytes)),
        1 => Just(Damage::DropNewline),
    ]
}

fn damaged(mut bytes: Vec<u8>, damage: &Damage) -> Vec<u8> {
    match damage {
        Damage::Flip(at, byte) => {
            let at = at.index(bytes.len());
            bytes[at] = *byte;
        }
        Damage::Cut(at) => bytes.truncate(at.index(bytes.len() + 1)),
        Damage::Insert(at, extra) => {
            let at = at.index(bytes.len() + 1);
            bytes.splice(at..at, extra.iter().copied());
        }
        Damage::DropNewline => {
            bytes.pop();
        }
    }
    bytes
}

proptest! {
    #![proptest_config(g::config(
        concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/wire_requests.txt"),
        512,
    ))]

    #[test]
    fn a_damaged_recorded_request_is_refused_or_decodes_to_a_request_that_round_trips(
        seed in any::<prop::sample::Index>(),
        damage in damage(),
    ) {
        let all: Vec<&str> = seeds().collect();
        let bytes = damaged(framed(all[seed.index(all.len())]), &damage);
        let end = bytes.iter().position(|byte| *byte == b'\n');
        let frame = match read_frame(bytes.as_slice()) {
            Err(error) => {
                prop_assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
                prop_assert_eq!(end, None, "a newline-terminated frame was refused: {}", error);
                return Ok(());
            }
            Ok(frame) => frame,
        };
        prop_assert_eq!(Some(frame.len() - 1), end, "the frame is not the bytes up to the first newline");
        prop_assert_eq!(&frame[..], &bytes[..frame.len()]);
        if let Ok(request) = serde_json::from_slice::<Request>(&frame) {
            round_trips(&request)?;
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic_the_frame_reader_or_the_decoder(
        bytes in prop::collection::vec(any::<u8>(), 0..512),
    ) {
        if let Ok(frame) = read_frame(bytes.as_slice())
            && let Ok(request) = serde_json::from_slice::<Request>(&frame)
        {
            round_trips(&request)?;
        }
    }
}
