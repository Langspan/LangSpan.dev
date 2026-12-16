use std::cell::RefCell;

thread_local! {
    static CAPTURED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

pub(super) fn captured<R>(work: impl FnOnce() -> R) -> (R, Vec<String>) {
    let outer = CAPTURED.with(|lines| lines.replace(Some(Vec::new())));
    let result = work();
    let lines = CAPTURED.with(|lines| lines.replace(outer));
    (result, lines.unwrap_or_default())
}

pub(super) fn say(text: impl std::fmt::Display) {
    CAPTURED.with(|lines| match lines.borrow_mut().as_mut() {
        Some(lines) => lines.push(text.to_string()),
        None => println!("{text}"),
    });
}
