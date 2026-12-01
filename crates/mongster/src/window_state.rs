use gpui::{App, Bounds, WindowBounds, px, size};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct WindowState {
    size: [f32; 2],
    maximized: bool,
    fullscreen: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            size: [1180., 800.],
            maximized: false,
            fullscreen: false,
        }
    }
}

impl WindowState {
    pub fn bounds(self, cx: &App) -> WindowBounds {
        let [width, height] = self.size;
        let size = if width.is_finite() && height.is_finite() && width > 0. && height > 0. {
            size(px(width.max(820.)), px(height.max(520.)))
        } else {
            size(px(1180.), px(800.))
        };
        let bounds = Bounds::centered(None, size, cx);
        if self.fullscreen {
            WindowBounds::Fullscreen(bounds)
        } else if self.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }
    }
}

#[cfg(test)]
mod tests {}
