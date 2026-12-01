//! The window's own chrome: the titlebar drag area and, where the app draws
//! them, the caption buttons and resize handles.
use crate::popover::AnchorSlot;
use gpui::{
    InteractiveElement, MouseButton, ParentElement, Styled, Window, WindowControlArea, div,
};

pub(crate) mod window_chrome;

/// Windows has no caption of its own (`appears_transparent`), so the app
/// draws the window controls. Test windows keep the captionless geometry
/// that Linux tests get from server decorations.
#[cfg(target_os = "windows")]
const WINDOWS_CONTROLS: bool = cfg!(not(test));

/// The room macOS's own window buttons take at the left of the title bar.
pub(crate) fn leading_controls_width(window: &Window) -> f32 {
    if cfg!(target_os = "macos") && !window.is_fullscreen() {
        // The lights sit 12 px in; three 12 px lights 8 px apart, and a
        // 12 px margin after them.
        12. + 3. * 12. + 2. * 8. + 12.
    } else {
        0.
    }
}

pub(crate) fn client_controls_width(window: &Window) -> f32 {
    #[cfg(target_os = "linux")]
    if !window.is_fullscreen()
        && matches!(
            window.window_decorations(),
            gpui::Decorations::Client { .. }
        )
    {
        return window_chrome::CONTROLS_WIDTH;
    }
    #[cfg(target_os = "windows")]
    if WINDOWS_CONTROLS && !window.is_fullscreen() {
        return window_chrome::CONTROLS_WIDTH;
    }
    let _ = window;
    0.
}

/// macOS must receive button clicks as app content. Only blank titlebar
/// regions initiate native dragging or the system double-click action.
/// Client-decorated Linux windows also need explicit native drag requests.
/// Windows hit-tests the drag area as the caption, which drags, snaps and
/// maximizes on double-click natively.
pub(crate) fn titlebar_drag_area() -> gpui::Div {
    let bounds = AnchorSlot::default();
    div()
        .relative()
        .h_full()
        .child(bounds.probe())
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            if (cfg!(target_os = "macos")
                || (cfg!(target_os = "linux")
                    && matches!(
                        window.window_decorations(),
                        gpui::Decorations::Client { .. }
                    )))
                && bounds.get().is_some_and(|b| b.contains(&event.position))
            {
                // Check the measured spacer as well as GPUI's cached hit test:
                // native gestures must never start over a neighboring control.
                cx.stop_propagation();
                if event.click_count == 2 {
                    // macOS does what the system's double-click setting
                    // says; GPUI leaves Linux's to the app: maximize, or
                    // restore when maximized.
                    if cfg!(target_os = "macos") {
                        window.titlebar_double_click();
                    } else {
                        window.zoom_window();
                    }
                } else if event.click_count == 1 {
                    window.start_window_move();
                }
            }
        })
}
