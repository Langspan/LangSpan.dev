# One definition of what default status omits

At b65d3f87, status_view exhaustively destructures State, including every field intentionally left out. Its result independently rebuilt the omitted values from 21 empty initializers. State derives Default. Every removed initializer was the default for its type. Keeping the exhaustive input pattern means adding a State field still requires an explicit decision. The output now copies only the fields the view actually returns, moves its filtered session map into the result and clears briefing keys in the map it already owns. A session's omitted key list, ordering, deadlines and reported counts keep their original representations.

Under the frozen production census the source change removes 21 net lines. It replaces neither the core decision nor the later 48 KiB trimming step. No dependency changes.

The differential replay starts from the same booted state on both implementations. It applies the events in eleven retained decision fixture suites, queries Status after each step, then exercises 256 generated session/intent/admission/prompt sequences with seed 763 and times around the one-hour visibility boundary. A refused generated decision can leave the state unchanged. This is a projection equivalence check. It does not claim that every generated command succeeded. Both versions produced the same 6,083 serialized status decisions across 315 recorded and 5,768 generated steps. The uncompressed output SHA-256 was 183d744302ba15aa410f60c44d97462ce0ed04e18f24997dbe8d0d201c5b8ca0.

The case generator and standalone Rust driver are under benchmarks/source-footprint. Give each driver a separate Cargo package and target directory. Each manifest needs langspan-core as a path dependency from the revision under test and serde_json =1.0.154 with preserve_order enabled. Copy status-replay.rs to its src/main.rs. The input file must be new.

```sh
python3 -I -B benchmarks/source-footprint/status-cases.py crates/langspan-core/tests/golden/decisions "$DATA/cases.jsonl"
cargo run --offline --quiet --manifest-path "$OLD/Cargo.toml" < "$DATA/cases.jsonl" > "$DATA/before"
cargo run --offline --quiet --manifest-path "$NEW/Cargo.toml" < "$DATA/cases.jsonl" > "$DATA/after"
cmp "$DATA/before" "$DATA/after"
shasum -a 256 "$DATA/after"
```
