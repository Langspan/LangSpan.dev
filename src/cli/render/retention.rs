//! Retention.

use crate::time::clock::utc;

/// `bytes` in the largest binary unit that keeps a whole number.
fn sized(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{} KiB", bytes / 1024),
        _ => format!("{} MiB", bytes / 1_048_576),
    }
}

pub(super) fn print_compaction(report: &langspan_core::CompactionReport) {
    let verb = if report.applied {
        "deleting"
    } else {
        "would delete"
    };
    let range = match (report.first_seq, report.last_seq) {
        (Some(first), Some(last)) => format!("seq {first}..{last}, "),
        _ => String::new(),
    };
    println!(
        "{verb} {} events ({range}before {}) and {} receipts",
        grouped(report.events),
        utc(report.cutoff_ms),
        grouped(report.receipts)
    );
    match report.snapshot_seq {
        Some(seq) => println!("snapshot at seq {seq}; about {} freed", sized(report.bytes)),
        None if report.held_by.is_none() => {
            println!("no snapshot: no event is older than the window");
        }
        None => {}
    }
    if let Some(held) = &report.held_by {
        println!("events are kept from there on: {held}");
    }
    if !report.applied {
        println!("dry run: add --apply to compact");
    }
}

/// `n` with a comma between each group of three digits.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod time_tests {
    #[test]
    fn sizes_read_as_people_write_them() {
        assert_eq!(super::sized(1023), "1023 bytes");
        assert_eq!(super::sized(2048), "2 KiB");
        assert_eq!(super::sized(410 * 1_048_576 + 5), "410 MiB");
    }
}
