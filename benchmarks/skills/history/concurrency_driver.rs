// A barrier releases 16 independent writers into the historical policy module.
mod local;
mod policy;
type Error = Box<dyn std::error::Error + Send + Sync>;
use std::{path::PathBuf, sync::Barrier, thread};
fn main() -> Result<(), Error> {
    let dir = PathBuf::from(std::env::args_os().nth(1).unwrap()).canonicalize()?;
    let workers = 16;
    let ready = Barrier::new(workers);
    let results = thread::scope(|scope| {
        let mut joins = Vec::new();
        for i in 0..workers {
            let (dir, ready) = (&dir, &ready);
            joins.push(scope.spawn(move || {
                ready.wait();
                policy::enable(dir, dir, &format!("worker-{i}")).is_ok()
            }));
        }
        joins
            .into_iter()
            .filter_map(|j| j.join().ok())
            .filter(|ok| *ok)
            .count()
    });
    println!(
        "{}",
        serde_json::json!({"successful":results,"branches":
        policy::grants(&dir)?.into_iter().map(|g|g.branch).collect::<Vec<_>>()})
    );
    Ok(())
}
