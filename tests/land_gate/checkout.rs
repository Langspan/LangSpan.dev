use super::*;

const MORE_TEMPORARY_NAMES_THAN_ONE_LANDING_USES: usize = 64;
const STALE: usize = MORE_TEMPORARY_NAMES_THAN_ONE_LANDING_USES;

fn after_a_killed_process_with_the_same_pid_left_every_old_checkout_name(
    w: &World,
    args: &[&str],
) -> (Output, PathBuf) {
    let mut args = args.to_vec();
    args.extend(["--session", "s1"]);
    let model = w.command(&args, &[]);
    let script = format!(
        r#"i=0
while [ $i -lt {STALE} ]; do
  stale="$TMPDIR/langspan-check-$$-$i"
  if [ $((i % 2)) -eq 0 ]; then mkdir "$stale" && echo left > "$stale/left.txt"; else echo left > "$stale"; fi
  i=$((i+1))
done
echo $$ > "$TMPDIR/stale-pid"
exec "$0" "$@""#
    );
    let mut command = Process::new("sh");
    command
        .arg("-c")
        .arg(script)
        .arg(model.get_program())
        .args(model.get_args())
        .current_dir(model.get_current_dir().unwrap())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (name, value) in model.get_envs() {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let output = command.output().unwrap();
    let pid = fs::read_to_string(w.base.join("stale-pid")).unwrap();
    (
        output,
        w.base.join(format!("langspan-check-{}", pid.trim())),
    )
}

#[test]
fn a_stale_non_empty_entry_at_the_old_checkout_name_neither_blocks_nor_is_removed() {
    let w = World::new();
    let mine = w.commit("Alice", "mine.txt", "mine\n");
    let (landed, stale) =
        after_a_killed_process_with_the_same_pid_left_every_old_checkout_name(&w, &["land", &mine]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert!(said.contains("LANDED "), "{said}");
    assert_eq!(w.hub_file("mine.txt").as_deref(), Some("mine\n"));
    for i in 0..STALE {
        let entry = PathBuf::from(format!("{}-{i}", stale.display()));
        let left = if i % 2 == 0 {
            entry.join("left.txt")
        } else {
            entry
        };
        assert_eq!(
            fs::read_to_string(&left).ok().as_deref(),
            Some("left\n"),
            "{} is not the gate's and stays as it was",
            left.display()
        );
    }
    let old_prefix = format!("{}-", stale.file_name().unwrap().to_str().unwrap());
    let gates_own_left: Vec<String> = fs::read_dir(&w.base)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| {
            name.strip_prefix(&old_prefix)
                .is_some_and(|rest| rest.contains('-'))
        })
        .collect();
    assert_eq!(
        gates_own_left,
        Vec::<String>::new(),
        "the gate removes its own checkouts"
    );
}
