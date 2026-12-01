use langspan_core::{Command, Event, State, apply, decide};
use serde_json::Value;
use std::io::{self, BufRead, Write};
fn main() {
    let mut state = State::default();
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let step: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if step["reset"] == true {
            state = State::default();
            apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
            continue;
        }
        let now = step["now"].as_u64().unwrap();
        let events = if step["command"].is_null() {
            serde_json::from_value::<Vec<Event>>(step["events"].clone()).unwrap()
        } else {
            let command: Command = serde_json::from_value(step["command"].clone()).unwrap();
            decide(&state, &command, step["name"].as_str().unwrap(), now).events
        };
        for event in events {
            apply(&mut state, &event).unwrap();
        }
        let status = decide(&state, &Command::Status, "view", now);
        serde_json::to_writer(&mut output, &status).unwrap();
        writeln!(output).unwrap();
    }
}
