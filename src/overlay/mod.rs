//! Always-on-top microphone overlay: a layered per-pixel-alpha window that
//! shows the microphone state, supports dragging/resizing, click-through lock
//! and visibility modes. No GUI framework, no image assets - the glyph is
//! rasterized in `raster`.

pub mod raster;
mod window;

pub use raster::HudKind;
pub use window::{OverlayHandle, OverlayOptions, VisibilityMode, position_on_screen};
