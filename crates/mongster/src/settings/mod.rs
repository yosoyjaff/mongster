//! The appearance the theme reads: the palettes, accents and the
//! preferences that pick among them.
mod palettes;
mod preferences;
pub(crate) use palettes::{ACCENTS, PALETTES, palette, swatch};
pub(crate) use preferences::Preferences;
