pub fn window(
    now_ms: u64,
    ran_ms: u64,
    age_at_send_ms: u64,
    finish_on_boot_clock: Option<u64>,
) -> Option<(u64, u64)> {
    let duration = ran_ms.min(2 * 60 * 60 * 1000);
    match finish_on_boot_clock {
        Some(finish) => {
            let elapsed = now_ms.checked_sub(finish)?;
            if age_at_send_ms > elapsed || ran_ms > finish {
                return None;
            }
            Some((finish - duration, finish))
        }
        None => {
            let finish = now_ms.saturating_sub(age_at_send_ms);
            Some((finish.saturating_sub(duration), finish))
        }
    }
}
