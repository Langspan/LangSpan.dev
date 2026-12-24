use super::*;
use crate::daemon::unix::Activity;
use tokio::net::UnixStream;

#[tokio::test(flavor = "current_thread")]
async fn a_request_whose_caller_closed_is_no_longer_waited_for() {
    let (jobs, asked) = mpsc::channel();
    let context = Context {
        sender: jobs,
        config: Config::default(),
        directory: std::env::temp_dir(),
        activity: Activity::new(),
    };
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
