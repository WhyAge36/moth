//! The `[theme]` table of an app's config: colours as `#rrggbb`.

use serde::Deserialize;

use crate::style::{Colours, Palette};

/// Colours, as `#rrggbb` (the `#` is optional). Everything left out keeps
/// the apps' own look; the shades in between (hover, selection) are mixed
/// from `surface` and `text`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub background: Option<String>,
    pub surface: Option<String>,
    pub text: Option<String>,
    pub muted: Option<String>,
    pub faint: Option<String>,
    pub accent: Option<String>,
    pub error: Option<String>,
}

impl Theme {
    /// Names the first colour that is not `#rrggbb`.
    pub fn check(&self) -> Result<(), String> {
        for (field, value) in self.fields() {
            if let Some(value) = value
                && parse_colour(value).is_none()
            {
                return Err(format!(
                    "theme.{field}: \"{value}\" is not a colour like \"#3ec6ff\""
                ));
            }
        }
        Ok(())
    }

    pub fn palette(&self) -> Palette {
        let colour = |value: &Option<String>| value.as_deref().and_then(parse_colour);
        Palette::from_colours(&Colours {
            background: colour(&self.background),
            surface: colour(&self.surface),
            text: colour(&self.text),
            muted: colour(&self.muted),
            faint: colour(&self.faint),
            accent: colour(&self.accent),
            error: colour(&self.error),
        })
    }

    fn fields(&self) -> [(&'static str, &Option<String>); 7] {
        [
            ("background", &self.background),
            ("surface", &self.surface),
            ("text", &self.text),
            ("muted", &self.muted),
            ("faint", &self.faint),
            ("accent", &self.accent),
            ("error", &self.error),
        ]
    }
}

/// `#rrggbb` or `rrggbb` as RGB.
pub fn parse_colour(text: &str) -> Option<[u8; 3]> {
    let hex = text.strip_prefix('#').unwrap_or(text);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_checked() {
        assert_eq!(parse_colour("#3ec6ff"), Some([0x3e, 0xc6, 0xff]));
        assert_eq!(parse_colour("78baFF"), Some([0x78, 0xba, 0xff]));
        assert_eq!(parse_colour("#123"), None);
        assert_eq!(parse_colour("white"), None);
        let theme = Theme {
            accent: Some("blue".into()),
            ..Theme::default()
        };
        assert!(theme.check().unwrap_err().starts_with("theme.accent"));
    }
}
