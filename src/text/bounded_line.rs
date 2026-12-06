use std::io::BufRead;

#[derive(Debug, PartialEq, Eq)]
pub enum BoundedLine {
    Read,
    TooLong,
    End,
}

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
    fn the_byte_limit_excludes_the_newline_and_accepts_an_empty_line() {
        let mut input: &[u8] = b"ab\n\nab";
        let mut buffer = Vec::new();
        for (limit, expected) in [(2, b"ab".as_slice()), (0, b""), (2, b"ab")] {
            assert_eq!(
                read_bounded_line(&mut input, &mut buffer, limit).unwrap(),
                BoundedLine::Read
            );
            assert_eq!(buffer, expected);
        }
        assert_eq!(
            read_bounded_line(&mut input, &mut buffer, 0).unwrap(),
            BoundedLine::End
        );
    }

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
