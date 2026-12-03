//! The LangSpan mark as pixel art, shared by the setup guide and Live:
//! `docs/assets/brand/langspan-icon-light.svg` sampled at 24 × 24 and cropped to 20 × 20 and drawn
//! with half blocks, two pixels to a terminal cell.

/// `k` ink, `c` coral, `s` slate, `.` empty: the icon's three colours.
const PIXELS: [&str; 20] = [
    "..........kkk.......",
    "........kkkk.ccc....",
    "......kkkk.ccccsss..",
    "....kkkkkccccsssss..",
    "..kkkkkcccccssss....",
    ".kkkkcccccssss......",
    "kkkcccccssss.kk.....",
    "kkccccssss.c.kkkk...",
    "kkcccsss..cccc.kkkk.",
    "kkkccc......cccckkkk",
    "kkkkcccc......ccckkk",
    ".kkkk.cccc..sssccckk",
    "...kkkk.c.sssscccckk",
    ".....kk.ssssccccckkk",
    "......ssssccccckkkk.",
    "....ssssccccckkkkk..",
    "..ssssscccckkkkk....",
    "..ssscccc.kkkk......",
    "....ccc.kkkk........",
    ".......kkk..........",
];

/// Columns and rows the mark takes.
pub(crate) const WIDTH: u16 = 20;
#[cfg(test)]
pub(crate) const HEIGHT: u16 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ink {
    /// The terminal's own text colour, so the mark suits light and dark themes.
    Text,
    Coral,
    Slate,
}

/// One cell: its glyph, the ink of its foreground and of its background.
pub(crate) type Cell = (char, Option<Ink>, Option<Ink>);

/// The mark's rows of cells. Without `colour`, every pixel is text ink and
/// the mark is one silhouette. Text ink is only ever a foreground, since a
/// terminal has no way to paint its text colour as a background.
pub(crate) fn cells(colour: bool) -> Vec<Vec<Cell>> {
    let ink = |pixel: u8| match pixel {
        b'.' => None,
        b'c' if colour => Some(Ink::Coral),
        b's' if colour => Some(Ink::Slate),
        _ => Some(Ink::Text),
    };
    let empty: &[u8] = &[];
    PIXELS
        .chunks(2)
        .map(|pair| {
            let top = pair.first().map_or(empty, |row| row.as_bytes());
            let bottom = pair.get(1).map_or(empty, |row| row.as_bytes());
            top.iter()
                .zip(bottom)
                .map(|(a, b)| match (ink(*a), ink(*b)) {
                    (None, None) => (' ', None, None),
                    (Some(a), None) => ('▀', Some(a), None),
                    (None, Some(b)) => ('▄', Some(b), None),
                    (Some(a), Some(b)) if a == b => ('█', Some(a), None),
                    (Some(Ink::Text), Some(b)) => ('▀', Some(Ink::Text), Some(b)),
                    (Some(a), Some(b)) => ('▄', Some(b), Some(a)),
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_is_twenty_pixels_square_and_text_ink_is_never_a_background() {
        assert!(PIXELS.iter().all(|row| row.len() == usize::from(WIDTH)));
        for colour in [true, false] {
            let rows = cells(colour);
            assert_eq!(rows.len(), usize::from(HEIGHT));
            assert!(rows.iter().all(|r| r.len() == usize::from(WIDTH)));
            assert!(
                rows.iter()
                    .flatten()
                    .all(|(_, _, bg)| *bg != Some(Ink::Text))
            );
        }
        assert!(
            cells(false)
                .iter()
                .flatten()
                .all(|(_, fg, bg)| bg.is_none() && *fg != Some(Ink::Coral))
        );
        assert!(
            cells(true)
                .iter()
                .flatten()
                .any(|(_, fg, _)| *fg == Some(Ink::Coral))
        );
    }
}
