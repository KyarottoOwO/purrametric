use chain::Theme;
use gpui::{App, Global, Hsla, rgb, rgba};

pub const FONT: &str = "Segoe UI Variable Text";

/// The colours of a theme, named by what they are for.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub background: Hsla,
    pub panel: Hsla,
    pub raised: Hsla,
    pub hover: Hsla,
    pub line: Hsla,
    pub strong_line: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub soft_accent: Hsla,
    pub good: Hsla,
    pub warning: Hsla,
    pub bad: Hsla,
    pub spectrum_before: Hsla,
    pub spectrum_after: Hsla,
}

impl Palette {
    fn of(theme: Theme) -> Palette {
        match theme {
            Theme::Charcoal => Palette {
                background: rgb(0x161614).into(),
                panel: rgb(0x1b1b19).into(),
                raised: rgb(0x252522).into(),
                hover: rgb(0x2f2f2b).into(),
                line: rgb(0x2b2b27).into(),
                strong_line: rgb(0x45443e).into(),
                text: rgb(0xedece6).into(),
                muted: rgb(0xaaa89f).into(),
                faint: rgb(0x7d7b72).into(),
                accent: rgb(0xf0a052).into(),
                on_accent: rgb(0x201305).into(),
                soft_accent: rgba(0xf0a05226).into(),
                good: rgb(0x93c47d).into(),
                warning: rgb(0xe5c05b).into(),
                bad: rgb(0xe2705f).into(),
                spectrum_before: rgba(0xedece616).into(),
                spectrum_after: rgba(0xf0a05229).into(),
            },
            Theme::Cream => Palette {
                background: rgb(0xf7f4ed).into(),
                panel: rgb(0xefebe1).into(),
                raised: rgb(0xffffff).into(),
                hover: rgb(0xe7e1d4).into(),
                line: rgb(0xe0dacb).into(),
                strong_line: rgb(0xc4bba8).into(),
                text: rgb(0x26231c).into(),
                muted: rgb(0x635c4e).into(),
                faint: rgb(0x7a7262).into(),
                accent: rgb(0xb85a12).into(),
                on_accent: rgb(0xfffaf3).into(),
                soft_accent: rgba(0xb85a1224).into(),
                good: rgb(0x4f8a3a).into(),
                warning: rgb(0xb0810c).into(),
                bad: rgb(0xb8412f).into(),
                spectrum_before: rgba(0x26231c14).into(),
                spectrum_after: rgba(0xb85a1229).into(),
            },
            Theme::Plum => Palette {
                background: rgb(0x18131b).into(),
                panel: rgb(0x1f1823).into(),
                raised: rgb(0x2b2231).into(),
                hover: rgb(0x372b3f).into(),
                line: rgb(0x32283a).into(),
                strong_line: rgb(0x524360).into(),
                text: rgb(0xf2eaf4).into(),
                muted: rgb(0xb6a7bd).into(),
                faint: rgb(0x88778f).into(),
                accent: rgb(0xf49ac1).into(),
                on_accent: rgb(0x2b0c1b).into(),
                soft_accent: rgba(0xf49ac126).into(),
                good: rgb(0x9fd3a8).into(),
                warning: rgb(0xecc873).into(),
                bad: rgb(0xec7a78).into(),
                spectrum_before: rgba(0xf2eaf416).into(),
                spectrum_after: rgba(0xf49ac129).into(),
            },
        }
    }

    /// The accent and background of a theme, for picking one.
    pub fn preview(theme: Theme) -> (Hsla, Hsla) {
        let palette = Palette::of(theme);
        (palette.background, palette.accent)
    }
}

struct Current(Palette);

impl Global for Current {}

pub fn set(theme: Theme, cx: &mut App) {
    cx.set_global(Current(Palette::of(theme)));
    cx.refresh_windows();
}

pub fn palette(cx: &App) -> Palette {
    cx.global::<Current>().0
}
