//! The built-in themes' colors and a document's own over them, as sRGB
//! `[r, g, b, a]`. Every painter reads its colors from here, so a panel is
//! the same blue on the desktop player, in the designer and on the web.

use blockloom_core::ui::{UiKind, UiTheme, UiTokens};

pub type Rgba = [f32; 4];

const NONE: Rgba = [0., 0., 0., 0.];
const BLACK: Rgba = [0., 0., 0., 1.];
const WHITE: Rgba = [1., 1., 1., 1.];
/// What a color nobody could read comes out as, so it is noticed.
pub const MISSING: Rgba = [1., 0., 1., 1.];

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`, with or without the `#`.
pub fn parse_hex(text: &str) -> Option<Rgba> {
    let hex = text.strip_prefix('#').unwrap_or(text);
    if !hex.is_ascii() {
        return None;
    }
    let digit = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok();
    let pair = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    let bytes: Vec<u8> = match hex.len() {
        3 | 4 => (0..hex.len())
            .map(|i| digit(i).map(|d| d * 17))
            .collect::<Option<_>>()?,
        6 | 8 => (0..hex.len() / 2)
            .map(|i| pair(i * 2))
            .collect::<Option<_>>()?,
        _ => return None,
    };
    let channel = |i: usize| bytes.get(i).map_or(1., |b| *b as f32 / 255.);
    Some([channel(0), channel(1), channel(2), channel(3)])
}

/// A hex color, or the stand-in that makes a typo visible.
pub fn color(text: &str) -> Rgba {
    parse_hex(text).unwrap_or(MISSING)
}

/// A fresh widget's background, which a `background` property overrides.
pub fn background_for(theme: UiTheme, kind: UiKind, focused: bool) -> Rgba {
    let (panel, button, input, focused_input) = match theme {
        UiTheme::Dark => (
            [0.07, 0.09, 0.13, 0.88],
            [0.16, 0.20, 0.28, 0.95],
            [0.04, 0.05, 0.08, 0.95],
            [0.10, 0.16, 0.26, 0.98],
        ),
        UiTheme::Light => (
            [0.94, 0.96, 0.99, 0.94],
            [0.82, 0.86, 0.92, 0.98],
            [1.0, 1.0, 1.0, 0.98],
            [0.78, 0.87, 1.0, 1.0],
        ),
        UiTheme::HighContrast => (BLACK, [0.12, 0.12, 0.12, 1.], BLACK, [0.10, 0.20, 0.45, 1.]),
    };
    match kind {
        UiKind::Panel | UiKind::List | UiKind::ListView | UiKind::Tooltip => panel,
        UiKind::Button | UiKind::Toggle | UiKind::Select => button,
        UiKind::Input if focused => focused_input,
        UiKind::Input => input,
        _ => NONE,
    }
}

pub fn text_color(theme: UiTheme) -> Rgba {
    match theme {
        UiTheme::Dark => [0.93, 0.95, 0.98, 1.],
        UiTheme::Light => [0.08, 0.10, 0.14, 1.],
        UiTheme::HighContrast => WHITE,
    }
}

pub fn track_background(theme: UiTheme) -> Rgba {
    match theme {
        UiTheme::Dark => [0.04, 0.05, 0.08, 0.95],
        UiTheme::Light => [0.65, 0.69, 0.76, 1.0],
        UiTheme::HighContrast => BLACK,
    }
}

pub fn accent(theme: UiTheme) -> Rgba {
    match theme {
        UiTheme::Dark => [0.36, 0.60, 0.94, 1.],
        UiTheme::Light => [0.10, 0.38, 0.78, 1.],
        UiTheme::HighContrast => [1.0, 0.85, 0.0, 1.],
    }
}

pub fn toggle_color(theme: UiTheme, on: bool) -> Rgba {
    if on {
        return accent(theme);
    }
    match theme {
        UiTheme::Dark => [0.35, 0.38, 0.45, 0.9],
        UiTheme::Light => [0.58, 0.62, 0.68, 1.0],
        UiTheme::HighContrast => WHITE,
    }
}

/// The built-in themes, with a document's own colors over the theme it was
/// loaded with. A `set theme` to another theme gets that one's built-ins.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Palette {
    base: UiTheme,
    tokens: UiTokens,
}

impl Palette {
    pub fn new(base: UiTheme, tokens: UiTokens) -> Self {
        Self { base, tokens }
    }

    fn pick(&self, theme: UiTheme, token: impl Fn(&UiTokens) -> &Option<String>) -> Option<Rgba> {
        (theme == self.base)
            .then(|| token(&self.tokens).as_deref().map(color))
            .flatten()
    }

    pub fn background(&self, theme: UiTheme, kind: UiKind, focused: bool) -> Rgba {
        let token = match kind {
            UiKind::Panel | UiKind::List | UiKind::ListView | UiKind::Tooltip => {
                self.pick(theme, |t| &t.panel)
            }
            UiKind::Button | UiKind::Toggle | UiKind::Select => self.pick(theme, |t| &t.button),
            UiKind::Input if focused => self.pick(theme, |t| &t.input_focused),
            UiKind::Input => self.pick(theme, |t| &t.input),
            _ => None,
        };
        token.unwrap_or_else(|| background_for(theme, kind, focused))
    }

    pub fn text(&self, theme: UiTheme) -> Rgba {
        self.pick(theme, |t| &t.text)
            .unwrap_or_else(|| text_color(theme))
    }

    pub fn track(&self, theme: UiTheme) -> Rgba {
        self.pick(theme, |t| &t.track)
            .unwrap_or_else(|| track_background(theme))
    }

    pub fn accent(&self, theme: UiTheme) -> Rgba {
        self.pick(theme, |t| &t.accent)
            .unwrap_or_else(|| accent(theme))
    }

    pub fn toggle(&self, theme: UiTheme, on: bool) -> Rgba {
        if on {
            self.accent(theme)
        } else {
            self.pick(theme, |t| &t.toggle_off)
                .unwrap_or_else(|| toggle_color(theme, false))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_reads_every_length_and_refuses_the_rest() {
        assert_eq!(parse_hex("#fff"), Some(WHITE));
        assert_eq!(parse_hex("000f"), Some(BLACK));
        assert_eq!(parse_hex("#ff000080").map(|c| c[3]), Some(128. / 255.));
        assert_eq!(parse_hex("#336699").map(|c| c[2]), Some(0.6));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("#ggg"), None);
        assert_eq!(parse_hex("#é12"), None);
        assert_eq!(color("nope"), MISSING);
    }

    #[test]
    fn tokens_only_cover_the_theme_they_were_loaded_with() {
        let tokens = UiTokens {
            panel: Some("#102030".into()),
            button: Some("#345678".into()),
            ..Default::default()
        };
        let palette = Palette::new(UiTheme::Dark, tokens);
        assert_eq!(
            palette.background(UiTheme::Dark, UiKind::Select, false),
            color("#345678")
        );
        assert_eq!(
            palette.background(UiTheme::Light, UiKind::Select, false),
            background_for(UiTheme::Light, UiKind::Button, false)
        );
        assert_eq!(
            palette.background(UiTheme::Dark, UiKind::Panel, false),
            color("#102030")
        );
        assert_eq!(
            palette.background(UiTheme::Light, UiKind::Panel, false),
            background_for(UiTheme::Light, UiKind::Panel, false)
        );
    }
}
