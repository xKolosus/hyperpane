//! The colours and fonts the library's own drawing uses (focus rings, carets, selections,
//! scrollbars, charts). Everything else is set per widget by the app.

use crate::canvas::Color;
use crate::text::Font;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    /// Window background.
    pub bg: Color,
    /// Main text; focus rings.
    pub ink: Color,
    /// Secondary text: axis labels.
    pub muted: Color,
    /// Focused field border, chart bars.
    pub accent: Color,
    /// Text selection background.
    pub selection: Color,
    /// Border of a field holding an invalid value.
    pub error: Color,
    pub scrollbar: Color,
    /// Chart grid and axis.
    pub grid: Color,
    pub axis: Color,
    /// Text in charts and other library drawing.
    pub font: Font,
    /// Numbers in charts (tabular figures if the app has them).
    pub font_numeric: Font,
    pub font_numeric_strong: Font,
}

impl Theme {
    /// Neutral greys and a blue accent, with whatever fonts the app registered.
    pub fn neutral(font: Font) -> Theme {
        Theme {
            bg: Color::WHITE,
            ink: Color::hex(0x1A1A1A),
            muted: Color::hex(0x666666),
            accent: Color::hex(0x2563EB),
            selection: Color::hex(0xCFE0FF),
            error: Color::hex(0xC62828),
            scrollbar: Color::hex(0x666666).alpha(110),
            grid: Color::hex(0xE4E4E4),
            axis: Color::hex(0xC8C8C8),
            font,
            font_numeric: font,
            font_numeric_strong: font,
        }
    }

    /// Light text on near-black, for dark mode. The same roles as [`Theme::neutral`]; apps
    /// pick their own colours for their widgets to match.
    pub fn dark(font: Font) -> Theme {
        Theme {
            bg: Color::hex(0x17191D),
            ink: Color::hex(0xE8EAED),
            muted: Color::hex(0x9AA0A8),
            accent: Color::hex(0x7AA2FF),
            selection: Color::hex(0x2C4170),
            error: Color::hex(0xF2726B),
            scrollbar: Color::hex(0x9AA0A8).alpha(110),
            grid: Color::hex(0x2B2F36),
            axis: Color::hex(0x3B4049),
            font,
            font_numeric: font,
            font_numeric_strong: font,
        }
    }

    /// Whether the background is dark (by its luminance), for drawing that must contrast.
    pub fn is_dark(&self) -> bool {
        let Color { r, g, b, .. } = self.bg;
        (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) < 128.0
    }
}
