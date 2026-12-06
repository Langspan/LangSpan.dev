use std::io::BufRead;

/// One line read by `read_bounded_line`.
#[derive(Debug, PartialEq, Eq)]
pub enum BoundedLine {
    /// In the buffer, without its newline.
    Read,
    /// Longer than the bound: consumed up to its newline and discarded.
    TooLong,
    End,
}

/// Read one line of at most `max` bytes into `buffer`, never holding more.
pub fn read_bounded_line(
    reader: &mut impl BufRead,
    buffer: &mut Vec<u8>,
    max: usize,
) -> std::io::Result<BoundedLine> {
    buffer.clear();
    let (mut too_long, mut any) = (false, false);
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            break;
        }
        any = true;
        let newline = available.iter().position(|&b| b == b'\n');
        let (chunk, _) = available.split_at(newline.unwrap_or(available.len()));
        if !too_long {
            if buffer.len() + chunk.len() > max {
                too_long = true;
                buffer.clear();
            } else {
                buffer.extend_from_slice(chunk);
            }
        }
        let used = chunk.len() + usize::from(newline.is_some());
        reader.consume(used);
        if newline.is_some() {
            break;
        }
    }
    Ok(if !any {
        BoundedLine::End
    } else if too_long {
        BoundedLine::TooLong
    } else {
        BoundedLine::Read
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_is_discarded_without_being_held_and_the_next_is_read() {
        let text = format!("{}\nshort\nlast", "x".repeat(100));
        let mut reader = std::io::BufReader::with_capacity(7, text.as_bytes());
        let mut buffer = Vec::new();
        assert_eq!(
            read_bounded_line(&mut reader, &mut buffer, 10).unwrap(),
            BoundedLine::TooLong
        );
        assert!(buffer.len() <= 10);
        assert_eq!(
            read_bounded_line(&mut reader, &mut buffer, 10).unwrap(),
            BoundedLine::Read
        );
        assert_eq!(buffer, b"short");
        assert_eq!(
            read_bounded_line(&mut reader, &mut buffer, 10).unwrap(),
            BoundedLine::Read
        );
        assert_eq!(buffer, b"last");
        assert_eq!(
            read_bounded_line(&mut reader, &mut buffer, 10).unwrap(),
            BoundedLine::End
        );
    }
}
