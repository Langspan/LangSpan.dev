//! Exercise queue overflow independently of the socket write deadline.
use super::*;
use crate::daemon::connection::{Context, hold, serve_socket};
use crate::daemon::unix::{Activity, Config};
use crate::store::Store;
use langspan_core::{Command, FileState, Outcome};
use serde_json::{Value, json};
use std::{fs, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    sync::Semaphore,
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(10);

/// A current-thread runtime only runs the socket writer when this test yields.
#[tokio::test(flavor = "current_thread")]
async fn a_subscriber_that_stops_reading_is_sent_one_resync_and_closed() {
    let directory = std::env::temp_dir().join(format!("ls-sub-queue-{}", std::process::id()));
    crate::fs::local::new_private_directory(&directory).unwrap();
    let path = directory.join("state.sqlite3");
    let mut store = Store::open(&path).unwrap();
    let reader = EventReader::open(&path).unwrap();
    let register = Command::WorkspaceRegister {
        workspace_id: "app".into(),
        root: "/work/app".into(),
    };
    store.execute("register", &register, &register, 1).unwrap();

    let (control, controls) = mpsc::sync_channel(CONTROLS);
    let (jobs, _jobs) = mpsc::channel();
    let held = Arc::new(Semaphore::new(1));
    let permit = held.clone().try_acquire_owned().unwrap();
    let context = Context::new(
        jobs,
        Config::default(),
        directory.clone(),
        Hub(control),
        held,
        Activity::new(),
    );
    let (client, server) = UnixStream::pair().unwrap();
    let (rx, tx) = server.into_split();
    let request = json!({
        "version": protocol::PROTOCOL_VERSION, "request_id": "s-1",
        "command": {"op": "subscribe", "workspace_id": "app", "session_id": "bob",
                    "keys": [{"key": {"type": "file", "path": "src/a.rs"}, "below": true}]}
    });
    let server = tokio::spawn(async move {
        let first = serde_json::to_vec(&request).unwrap();
        hold((BufReader::new(rx), tx), permit, first, &context).await;
    });
    let first = tokio::task::spawn_blocking(move || controls.recv_timeout(WAIT))
        .await
        .unwrap()
        .unwrap();
    let Control::Subscribe(sub) = first else {
        panic!("expected a subscription")
    };
    let mut streams = BTreeMap::new();
    open(&mut streams, &reader, *sub);
    let mut lines = BufReader::new(client).lines();
    let ack = timeout(WAIT, lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ack: Value = serde_json::from_str(&ack).unwrap();
    assert_eq!(ack["type"], "subscribed");
    let start = ack["after_seq"].as_u64().unwrap();

    let change = Command::ObserveDisk {
        workspace_id: "app".into(),
        path: "src/a.rs".into(),
        before: None,
        after: FileState::Missing,
        related_operation_ids: Vec::new(),
    };
    assert_eq!(
        QUEUE_FRAMES, 256,
        "ADR 0043 bounds one connection to 256 frames"
    );
    for n in 0..=QUEUE_FRAMES {
        let recorded = store
            .execute(&format!("edit-{n}"), &change, &change, 2)
            .unwrap();
        assert!(matches!(recorded.outcome, Outcome::DiskObserved { .. }));
    }
    while pass(&mut streams, &reader).unwrap() {}
    assert!(streams.is_empty(), "the full queue ends the subscription");

    let last = start + QUEUE_FRAMES as u64;
    timeout(WAIT, async {
        for seq in start + 1..=last {
            let line = lines.next_line().await.unwrap().unwrap();
            let frame: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(frame["type"], "event");
            assert_eq!(frame["seq"], seq);
        }
        let line = lines.next_line().await.unwrap().unwrap();
        let resync: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            resync,
            json!({"type": "resync", "reason": "queue_full", "last_seq": last})
        );
        assert_eq!(lines.next_line().await.unwrap(), None);
        server.await.unwrap();
    })
    .await
    .expect("the writer sends the queued events, one resync, then EOF");

    drop((reader, store));
    fs::remove_dir_all(directory).unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn a_request_whose_caller_closed_is_no_longer_waited_for() {
    let directory = std::env::temp_dir();
    let (control, _controls) = mpsc::sync_channel(CONTROLS);
    let (jobs, asked) = mpsc::channel();
    let held = Arc::new(Semaphore::new(1));
    let context = Context::new(
        jobs,
        Config::default(),
        directory,
        Hub(control),
        held,
        Activity::new(),
    );
    for only_done_writing in [true, false] {
        let (mut client, server) = UnixStream::pair().unwrap();
        let context = context.clone();
        let served = tokio::spawn(async move { serve_socket(server.into_split(), &context).await });
        let request = crate::protocol::Request::new("r-1", Command::Status);
        client
            .write_all(&crate::protocol::encode(&request).unwrap())
            .await
            .unwrap();
        let mut job = loop {
            match asked.try_recv() {
                Ok(job) => break job,
                Err(_) => tokio::task::yield_now().await,
            }
        };
        if only_done_writing {
            client.shutdown().await.unwrap();
            let gone = timeout(Duration::from_millis(100), job.reply.closed()).await;
            assert!(gone.is_err(), "it still reads the answer");
        } else {
            drop(client);
            timeout(Duration::from_secs(2), job.reply.closed())
                .await
                .expect("noticed long before the request timeout");
        }
        drop(job);
        let _ = served.await;
    }
}
