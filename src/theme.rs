//! The colours and fonts the library's own drawing uses (focus rings, carets, selections,
//! scrollbars, charts). Everything else is set per widget by the app.

use crate::canvas::Color;
use crate::text::Font;

/// The colours of the system's high-contrast theme (on Windows, `GetSysColor`). Platform-free:
/// each platform fills it; tests use [`SystemColors::high_contrast_black`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SystemColors {
    pub window: Color,
    pub window_text: Color,
    pub highlight: Color,
    pub highlight_text: Color,
    pub button_face: Color,
    pub button_text: Color,
    pub gray_text: Color,
    pub hotlight: Color,
}

impl SystemColors {
    /// Windows' "Night sky" (high contrast black) colours, for tests and previews.
    pub fn high_contrast_black() -> SystemColors {
        SystemColors {
            window: Color::hex(0x000000),
            window_text: Color::hex(0xFFFFFF),
            highlight: Color::hex(0x1AEBFF),
            highlight_text: Color::hex(0x000000),
            button_face: Color::hex(0x000000),
            button_text: Color::hex(0xFFFFFF),
            gray_text: Color::hex(0x3FF23F),
            hotlight: Color::hex(0xFFFF00),
        }
    }

    /// Windows' "Desert" (high contrast white) colours.
    pub fn high_contrast_white() -> SystemColors {
        SystemColors {
            window: Color::hex(0xFFFAEF),
            window_text: Color::hex(0x3D3D3D),
            highlight: Color::hex(0x903909),
            highlight_text: Color::hex(0xFFF5E3),
            button_face: Color::hex(0xFFFAEF),
            button_text: Color::hex(0x3D3D3D),
            gray_text: Color::hex(0x676767),
            hotlight: Color::hex(0x1C5E75),
        }
    }
}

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

    /// A theme in the system's high-contrast colours (Windows' contrast themes): apps map
    /// their own palette onto the same [`SystemColors`] (backgrounds to `window`, text to
    /// `window_text`, selection and accents to `highlight`, disabled text to `gray_text`,
    /// links to `hotlight`).
    pub fn system_contrast(c: &SystemColors, font: Font) -> Theme {
        Theme {
            bg: c.window,
            ink: c.window_text,
            muted: c.gray_text,
            accent: c.highlight,
            selection: c.highlight,
            error: c.hotlight,
            scrollbar: c.window_text,
            grid: c.gray_text,
            axis: c.window_text,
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
