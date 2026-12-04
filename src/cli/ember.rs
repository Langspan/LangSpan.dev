//! Ember, LangSpan's mark and character (ADR 0063 item 20): a deep-red
//! pixel ant in flat blocks, seen from the side, drawn with half blocks,
//! two pixels to a terminal cell. Its antenna tips are the status light,
//! and the interface always names the state in a word beside it.

/// Where the run is, as the antenna tips show it. The home screen and setup
/// show Ember resting; the run view's corner presence (slice 2's control
/// pane) shows the rest.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mood {
    Resting,
    Forming,
    Working,
    /// A piece has just shipped: teal, with a hop.
    Shipped,
    /// The run waits on the owner: amber, with a raised sign, and still.
    Waiting,
}

/// The tips' colour, by name; each surface picks the shade it can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Light {
    Dim,
    Amber,
    Teal,
}

impl Mood {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const ALL: [Mood; 5] = [
        Mood::Resting,
        Mood::Forming,
        Mood::Working,
        Mood::Shipped,
        Mood::Waiting,
    ];

    /// The word shown beside Ember, which carries the state without colour.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Mood::Resting => "Resting",
            Mood::Forming => "Swarm forming",
            Mood::Working => "Working",
            Mood::Shipped => "Shipped",
            Mood::Waiting => "Waiting on you",
        }
    }

    pub(crate) fn light(self) -> Light {
        match self {
            Mood::Resting => Light::Dim,
            Mood::Forming | Mood::Waiting => Light::Amber,
            Mood::Working | Mood::Shipped => Light::Teal,
        }
    }
}

/// One frame of Ember: the mood and the two moves it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pose {
    pub(crate) mood: Mood,
    pub(crate) blink: bool,
    pub(crate) hop: bool,
}

/// How long a blink closes the eyes, and how often.
const BLINK_MS: u64 = 150;
const BLINK_EVERY_MS: u64 = 5000;
/// How long the hop lasts after a piece ships.
const HOP_MS: u64 = 400;

/// The pose `since_ms` after the mood began. Without `animate` every pose
/// is still. Waiting on the owner is always still, so the stop reads.
pub(crate) fn pose(mood: Mood, since_ms: u64, animate: bool) -> Pose {
    let moving = animate && mood != Mood::Waiting;
    Pose {
        mood,
        blink: moving && since_ms % BLINK_EVERY_MS >= BLINK_EVERY_MS - BLINK_MS,
        hop: moving && mood == Mood::Shipped && since_ms < HOP_MS,
    }
}

/// `b` body, `e` eye (body when blinking), `t` antenna tip, `s` the sign
/// raised while waiting, `.` empty. Facing right: the gaster, the waist,
/// then the head with its bar eye; six stub legs; two antennae.
const PIXELS: [&str; 12] = [
    ".sssss............",
    ".sssss............",
    ".sssss....t.....t.",
    "...s......t.....t.",
    "...s.......b...b..",
    "...s........b.b...",
    ".bbbbb..bbbbbbb...",
    "bbbbbbbbbbbbbebb..",
    "bbbbbbbbbbbbbebb..",
    ".bbbbb..bbbbbbb...",
    ".b.b.b...b.b.b....",
    "..................",
];

/// Columns and rows Ember takes.
pub(crate) const WIDTH: u16 = 18;
pub(crate) const HEIGHT: u16 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ink {
    /// The terminal's own text colour: every pixel, without colour.
    Text,
    Body,
    /// The antenna tips and the sign, in the mood's light.
    Tip,
}

/// One cell: its glyph, the ink of its foreground and of its background.
pub(crate) type Cell = (char, Option<Ink>, Option<Ink>);

/// Ember's rows of cells in `pose`. Without `colour`, every pixel is text
/// ink and the state is left to the word beside it. Text ink is only ever a
/// foreground, since a terminal can't paint its text colour as a background.
pub(crate) fn cells(pose: Pose, colour: bool) -> Vec<Vec<Cell>> {
    let ink = |pixel: u8| -> Option<Ink> {
        let ink = match pixel {
            b'b' => Ink::Body,
            b'e' if pose.blink => Ink::Body,
            b't' => Ink::Tip,
            b's' if pose.mood == Mood::Waiting => Ink::Tip,
            _ => return None,
        };
        Some(if colour { ink } else { Ink::Text })
    };
    // The hop lifts Ember two pixels, one cell row, into the room the sign
    // takes while waiting; waiting never hops.
    let row = |y: usize| -> &[u8] {
        let y = if pose.hop { y + 2 } else { y };
        PIXELS.get(y).map_or(&[], |r| r.as_bytes())
    };
    (0..usize::from(HEIGHT))
        .map(|cell| {
            let (top, bottom) = (row(2 * cell), row(2 * cell + 1));
            (0..usize::from(WIDTH))
                .map(|x| {
                    let at = |r: &[u8]| r.get(x).and_then(|p| ink(*p));
                    match (at(top), at(bottom)) {
                        (None, None) => (' ', None, None),
                        (Some(a), None) => ('▀', Some(a), None),
                        (None, Some(b)) => ('▄', Some(b), None),
                        (Some(a), Some(b)) if a == b => ('█', Some(a), None),
                        (Some(Ink::Text), Some(b)) => ('▀', Some(Ink::Text), Some(b)),
                        (Some(a), Some(b)) => ('▄', Some(b), Some(a)),
                    }
                })
                .collect()
        })
        .collect()
}

/// Ember's deep red, in true colour: kept apart from the coral of the rest
/// of the palette and from Claude's orange.
pub(crate) const BODY_RGB: [u8; 3] = [136, 16, 40];
/// The same red on a 256-colour terminal.
pub(crate) const BODY_INDEXED: u8 = 124;

/// A light's true colour, on a dark or a light background.
pub(crate) fn light_rgb(light: Light, on_light: bool) -> [u8; 3] {
    match (light, on_light) {
        (Light::Dim, false) => [110, 110, 118],
        (Light::Dim, true) => [128, 128, 136],
        (Light::Amber, false) => [232, 168, 56],
        (Light::Amber, true) => [184, 120, 16],
        (Light::Teal, false) => [56, 178, 166],
        (Light::Teal, true) => [16, 128, 120],
    }
}

/// A light on a 256-colour terminal.
pub(crate) fn light_indexed(light: Light) -> u8 {
    match light {
        Light::Dim => 243,
        Light::Amber => 214,
        Light::Teal => 37,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sprite_fills_its_cells_and_text_ink_is_never_a_background() {
        assert!(PIXELS.iter().all(|row| row.len() == usize::from(WIDTH)));
        assert_eq!(PIXELS.len(), 2 * usize::from(HEIGHT));
        for mood in Mood::ALL {
            for (blink, hop) in [(false, false), (true, true)] {
                for colour in [true, false] {
                    let rows = cells(Pose { mood, blink, hop }, colour);
                    assert_eq!(rows.len(), usize::from(HEIGHT));
                    assert!(rows.iter().all(|r| r.len() == usize::from(WIDTH)));
                    assert!(rows.iter().flatten().all(|c| c.2 != Some(Ink::Text)));
                }
            }
        }
    }
}
