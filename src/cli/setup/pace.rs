use std::time::Duration;

pub(super) fn hold_frame(duration: Duration) {
    std::thread::sleep(duration);
}
