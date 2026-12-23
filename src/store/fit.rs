//! Whether an answer fits its byte budget, decided without encoding what is
//! past the budget: shrinking an answer asks this after every part it drops.

use serde::Serialize;
use std::io::{Error, ErrorKind, Write};

/// The bytes that may still be written.
struct Budget(usize);

impl Write for Budget {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or(Error::from(ErrorKind::FileTooLarge))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Whether `value` encodes as JSON in at most `budget` bytes.
pub(super) fn fits<T: Serialize>(value: &T, budget: usize) -> bool {
    serde_json::to_writer(Budget(budget), value).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_fits_exactly_the_bytes_its_json_has() {
        for value in ["", "plain", "quote \" slash \\ line \n é"] {
            let row = (value, vec![1u64, 20, 300], Some(true));
            let bytes = serde_json::to_vec(&row).unwrap().len();
            assert!(fits(&row, bytes), "{value:?} at {bytes}");
            assert!(!fits(&row, bytes - 1), "{value:?} below {bytes}");
        }
    }

    #[test]
    fn a_value_that_cannot_be_encoded_does_not_fit() {
        let keyed = std::collections::BTreeMap::from([((1u8, 2u8), 3u8)]);
        assert!(!fits(&keyed, usize::MAX));
    }
}
