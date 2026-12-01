//! Preset colors: surface tints and ink. A theme has
//! no colour of its own; the accent comes from Settings → Accent.
#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub surface: u32,
    pub panel: u32,
    pub solid: u32,
    pub content: u32,
}
pub(crate) const PALETTES: &[(&str, &str, Palette, Palette)] = &[
    (
        "default",
        "Default",
        Palette {
            surface: 0x0d0d0d,
            panel: 0x060606,
            solid: 0x141414,
            content: 0xebebeb,
        },
        Palette {
            surface: 0xf5f5f5,
            panel: 0xffffff,
            solid: 0xffffff,
            content: 0x2e2e2e,
        },
    ),
    (
        "mongster",
        "Mongster",
        // Mongster's own theme, the one a new install starts with. Neutral black: bars and rail #101010, content near #070707, text
        // #e8e8e8. The light side is Default's.
        Palette {
            surface: 0x101010,
            panel: 0x050505,
            solid: 0x080808,
            content: 0xe8e8e8,
        },
        Palette {
            surface: 0xf5f5f5,
            panel: 0xffffff,
            solid: 0xffffff,
            content: 0x2e2e2e,
        },
    ),
    (
        "harbor",
        "Harbor",
        Palette {
            surface: 0x0b1018,
            panel: 0x060a10,
            solid: 0x121a26,
            content: 0xdbe4f0,
        },
        Palette {
            surface: 0xeef2f7,
            panel: 0xffffff,
            solid: 0xffffff,
            content: 0x1b2533,
        },
    ),
    (
        "moss",
        "Moss",
        Palette {
            surface: 0x0d110e,
            panel: 0x070a08,
            solid: 0x151b17,
            content: 0xdde5dc,
        },
        Palette {
            surface: 0xf1f4ee,
            panel: 0xffffff,
            solid: 0xffffff,
            content: 0x1f2a20,
        },
    ),
    (
        "ember",
        "Ember",
        Palette {
            surface: 0x120e0c,
            panel: 0x0a0706,
            solid: 0x1c1613,
            content: 0xecdfd6,
        },
        Palette {
            surface: 0xf7f2ee,
            panel: 0xffffff,
            solid: 0xffffff,
            content: 0x2d211b,
        },
    ),
    (
        "orchid",
        "Orchid",
        Palette {
            surface: 0x110d16,
            panel: 0x09070c,
            solid: 0x1a1522,
            content: 0xe6def0,
        },
        Palette {
            surface: 0xf4f0f8,
            panel: 0xffffff,
            solid: 0xffffff,
            content: 0x261e33,
        },
    ),
    (
        "tidepool",
        "Tidepool",
        Palette {
            surface: 0x0a1213,
            panel: 0x050a0b,
            solid: 0x111c1e,
            content: 0xd8e8e8,
        },
        Palette {
            surface: 0xedf5f5,
            panel: 0xffffff,
            solid: 0xffffff,
            content: 0x162a2b,
        },
    ),
    (
        "dune",
        "Dune",
        Palette {
            surface: 0x13110d,
            panel: 0x0b0a07,
            solid: 0x1d1a14,
            content: 0xebe3d2,
        },
        Palette {
            surface: 0xf6f1e7,
            panel: 0xfffdf8,
            solid: 0xfffdf8,
            content: 0x2e2819,
        },
    ),
    (
        "rosewood",
        "Rosewood",
        Palette {
            surface: 0x140e10,
            panel: 0x0b0809,
            solid: 0x1e1518,
            content: 0xefdfe3,
        },
        Palette {
            surface: 0xf8f0f2,
            panel: 0xffffff,
            solid: 0xffffff,
            content: 0x2f1f24,
        },
    ),
    (
        "glacier",
        "Glacier",
        Palette {
            surface: 0x0e1114,
            panel: 0x080a0c,
            solid: 0x161a1e,
            content: 0xe1e7ec,
        },
        Palette {
            surface: 0xf2f5f8,
            panel: 0xffffff,
            solid: 0xffffff,
            content: 0x20262d,
        },
    ),
    (
        "arcade",
        "Arcade",
        Palette {
            surface: 0x0f0b1a,
            panel: 0x08060f,
            solid: 0x181229,
            content: 0xece6ff,
        },
        Palette {
            surface: 0xf5f2fc,
            panel: 0xffffff,
            solid: 0xffffff,
            content: 0x231a3a,
        },
    ),
    (
        "ink",
        "Ink",
        Palette {
            surface: 0x000000,
            panel: 0x000000,
            solid: 0x0a0a0a,
            content: 0xf5f5f5,
        },
        Palette {
            surface: 0xffffff,
            panel: 0xffffff,
            solid: 0xffffff,
            content: 0x000000,
        },
    ),
    (
        // MongoDB Compass, from LeafyGreen (Compass's design system): the
        // dark navy surfaces and the MongoDB green.
        "compass",
        "Compass",
        Palette {
            surface: 0x001e2b,
            panel: 0x00141d,
            solid: 0x112733,
            content: 0xe8edeb,
        },
        Palette {
            surface: 0xf9fbfa,
            panel: 0xffffff,
            solid: 0xffffff,
            content: 0x001e2b,
        },
    ),
];
pub(crate) fn palette(id: &str, light: bool) -> Palette {
    let row = PALETTES.iter().find(|r| r.0 == id).unwrap_or(&PALETTES[0]);
    if light { row.3 } else { row.2 }
}

pub(crate) const ACCENTS: [(u32, &str); 6] = [
    (0x4da3f5, "Blue"),
    (0x8b5cf6, "Violet"),
    (0xec4899, "Pink"),
    (0xef4444, "Red"),
    (0xf59e0b, "Orange"),
    (0x10b981, "Green"),
];

/// A theme preset's chip: its surface, a panel over it and a dot in the
/// current accent.
pub(crate) fn swatch(surface: u32, panel: u32, solid: u32) -> gpui::AnyElement {
    use gpui::{IntoElement, ParentElement, Styled, div, px};
    div()
        .relative()
        .size_4()
        .overflow_hidden()
        .rounded(px(4.))
        .border_1()
        .border_color(crate::theme::content(0.15))
        .bg(gpui::rgb(surface))
        .child(
            div()
                .absolute()
                .top(px(2.))
                .bottom(px(2.))
                .left(px(4.))
                .right(px(-1.))
                .rounded_l(px(2.))
                .border_1()
                .border_color(gpui::rgb(solid))
                .bg(gpui::rgb(panel)),
        )
        .child(
            div()
                .absolute()
                .top(px(5.))
                .left(px(7.))
                .size(px(5.))
                .rounded_full()
                .bg(crate::theme::accent_color()),
        )
        .into_any_element()
}
