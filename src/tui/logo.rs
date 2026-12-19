use ratatui::{
    style::{Color, Style, Stylize},
    text::{Line, Span},
};

use super::motion::Palette;

pub const MIN_LOGO_COLUMNS: u16 = 60;
pub const LOGO_WIDTH: usize = 24;
pub const LOGO_PIXEL_HEIGHT: usize = 24;
pub const LOGO_ROWS: usize = LOGO_PIXEL_HEIGHT / 2;

const WARM_WHITE_RGB: Color = Color::Rgb(244, 243, 239);
const CORAL_RGB: Color = Color::Rgb(216, 120, 89);
const SLATE_RGB: Color = Color::Rgb(161, 161, 170);

pub const ICON_GRID: [&str; LOGO_PIXEL_HEIGHT] = [
    ".............WW.........",
    "...........WWWWW........",
    ".........WWWWW.CCCC.....",
    ".......WWWWW.CCCC.SSS...",
    ".....WWWWW.CCCCCSSSSS...",
    "...WWWWW.CCCCC.SSSS.....",
    "..WWWW.CCCCCSSSSS.......",
    ".WWWWCCCCCSSSSS.........",
    ".WWWCCCCCSSSS..WWWW.....",
    ".WWCCCCSSSS.CCC.WWWWW...",
    ".WWCCC.SS...CCCCC.WWWW..",
    ".WWWCCCC......CCCCC.WWW.",
    ".WWW.CCCCC......CCCCWWW.",
    "..WWWW.CCCCC...SS.CCCWW.",
    "...WWWWW.CCC.SSSSCCCCWW.",
    ".....WWWW..SSSSCCCCCWWW.",
    ".........SSSSSCCCCCWWWW.",
    ".......SSSSSCCCCC.WWWW..",
    ".....SSSS.CCCCC.WWWWW...",
    "...SSSSSCCCCC.WWWWW.....",
    "...SSS.CCCC.WWWWW.......",
    ".....CCCC.WWWWW.........",
    "........WWWWW...........",
    ".........WW.............",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ink {
    Primary,
    Coral,
    Slate,
}

impl Ink {
    fn from_byte(b: u8) -> Option<Self> {
        match b {
            b'W' => Some(Self::Primary),
            b'C' => Some(Self::Coral),
            b'S' => Some(Self::Slate),
            _ => None,
        }
    }

    fn color(self, palette: Palette) -> Color {
        match palette.accent().fg {
            Some(Color::Rgb(..)) => match self {
                Self::Primary if palette.light_background => Color::Rgb(21, 21, 19),
                Self::Primary => WARM_WHITE_RGB,
                Self::Coral => CORAL_RGB,
                Self::Slate if palette.light_background => Color::Rgb(63, 62, 68),
                Self::Slate => SLATE_RGB,
            },
            Some(Color::Indexed(..)) => match self {
                Self::Primary if palette.light_background => Color::Indexed(233),
                Self::Primary => Color::Indexed(255),
                Self::Coral => Color::Indexed(173),
                Self::Slate if palette.light_background => Color::Indexed(237),
                Self::Slate => Color::Indexed(248),
            },
            _ => match self {
                Self::Primary if palette.light_background => Color::Black,
                Self::Primary => Color::White,
                Self::Coral => Color::Yellow,
                Self::Slate => Color::DarkGray,
            },
        }
    }
}

fn push_cell(spans: &mut Vec<Span<'static>>, ch: char, style: Style) {
    if let Some(last) = spans.last_mut()
        && last.style == style
    {
        last.content.to_mut().push(ch);
        return;
    }
    spans.push(Span::styled(ch.to_string(), style));
}

fn logo_row_spans(
    top: &[u8],
    bottom: &[u8],
    palette: Palette,
    pad_right: bool,
) -> Vec<Span<'static>> {
    let mut cells: Vec<(char, Style)> = Vec::with_capacity(LOGO_WIDTH);
    for x in 0..LOGO_WIDTH {
        let t = top.get(x).copied().and_then(Ink::from_byte);
        let b = bottom.get(x).copied().and_then(Ink::from_byte);
        let cell = match (t, b) {
            (None, None) => (' ', Style::default()),
            (Some(top_ink), None) => ('▀', Style::default().fg(top_ink.color(palette))),
            (None, Some(bot_ink)) => ('▄', Style::default().fg(bot_ink.color(palette))),
            (Some(top_ink), Some(bot_ink)) if top_ink == bot_ink => {
                ('█', Style::default().fg(top_ink.color(palette)))
            }
            (Some(top_ink), Some(bot_ink)) => (
                '▀',
                Style::default()
                    .fg(top_ink.color(palette))
                    .bg(bot_ink.color(palette)),
            ),
        };
        cells.push(cell);
    }
    if !pad_right {
        while cells
            .last()
            .is_some_and(|(ch, style)| *ch == ' ' && *style == Style::default())
        {
            cells.pop();
        }
    }
    let mut spans = Vec::new();
    for (ch, style) in cells {
        push_cell(&mut spans, ch, style);
    }
    spans
}

pub fn welcome(palette: Palette, columns: u16) -> Vec<Line<'static>> {
    if !palette.color || columns < MIN_LOGO_COLUMNS {
        return vec![Line::from(vec![
            Span::styled("◆ ", palette.accent()),
            Span::raw("LangSpan").bold(),
            Span::raw("  say what you want built").dim(),
        ])];
    }

    let copy: [(usize, Span<'static>); 4] = [
        (3, Span::raw("LangSpan").bold()),
        (4, Span::raw("Say what you want built.").dim()),
        (5, Span::raw("Your agents split the work.").dim()),
        (7, Span::raw("/ for commands").dim()),
    ];

    let mut lines = Vec::with_capacity(LOGO_ROWS);
    for row in 0..LOGO_ROWS {
        let top = ICON_GRID[row * 2].as_bytes();
        let bottom = ICON_GRID[row * 2 + 1].as_bytes();
        let aside = copy
            .iter()
            .find(|(at, _)| *at == row)
            .map(|(_, s)| s.clone());
        let mut spans = logo_row_spans(top, bottom, palette, aside.is_some());
        if let Some(text) = aside {
            spans.push(Span::raw("  "));
            spans.push(text);
        }
        lines.push(Line::from(spans));
    }
    lines
}
