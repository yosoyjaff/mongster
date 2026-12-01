//! The welcome page: the first thing Mongster shows before a server is open.
//!
//! It takes Compass's welcome layout — the app logo beside the title and
//! the ways into a connection — and paints it with the theme's tokens: a 24px
//! title, 13px muted copy, solid and hairline buttons. Saved
//! connections sit underneath as cards, one click from being opened; a
//! right-click or the card's … button opens its menu (Edit, Remove…).
use crate::theme::*;
use gpui::{
    AnyElement, Context, FontWeight, Hsla, MouseButton, MouseDownEvent, Role, div, prelude::*, px,
    rgb,
};

use super::profiles::ConnectionProfile;
use super::shell::AppShell;

/// The tint of a server that is connected.
const CONNECTED: u32 = 0x57C7A4;

/// The welcome page. `saved` lists the saved connections, each with whether
/// it is connected right now.
pub(crate) fn welcome(
    saved: Vec<(ConnectionProfile, bool)>,
    cx: &mut Context<AppShell>,
) -> AnyElement {
    let hero = div()
        .flex()
        .items_center()
        .gap(px(40.))
        .child(logo(128.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .max_w(px(380.))
                .child(
                    div()
                        .text_size(px(24.))
                        .line_height(px(30.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(1.))
                        .child("Welcome to Mongster"),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(21.))
                        .text_color(content(0.5))
                        .child("To get started, connect to an existing MongoDB server or paste a connection string."),
                )
                .child(
                    div()
                        .pt(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(primary_button(
                            "mongster-welcome-new",
                            "Add new connection",
                            Some("plus"),
                            cx.listener(|this, _, _, cx| this.open_new_connection(cx)),
                        ))
                        .child(quiet_button(
                            "mongster-welcome-string",
                            "Paste connection string",
                            cx.listener(|this, _, _, cx| this.open_new_connection(cx)),
                        )),
                ),
        );

    let mut column = div()
        .w_full()
        .max_w(px(720.))
        .flex()
        .flex_col()
        .gap(px(48.))
        .child(div().flex().justify_center().child(hero));

    if !saved.is_empty() {
        column = column.child(saved_connections(saved, cx));
    }

    div()
        .id("mongster-welcome")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .items_center()
        .px(px(32.))
        .pt(px(96.))
        .pb(px(48.))
        .child(column)
        .into_any_element()
}

/// The saved connections, as a grid of cards.
fn saved_connections(
    saved: Vec<(ConnectionProfile, bool)>,
    cx: &mut Context<AppShell>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(content(0.07))
                .pb(px(8.))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.45))
                        .child(format!("SAVED CONNECTIONS ({})", saved.len())),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(10.))
                .children(saved.into_iter().map(|(profile, connected)| {
                    let id = profile.id.clone();
                    let menu_id = profile.id.clone();
                    let button_id = profile.id.clone();
                    // Neutral like the rest of the app, unless the connection
                    // has its own colour.
                    let (tile, ink) = match profile.color {
                        Some(color) => {
                            let color = Hsla::from(rgb(color));
                            (color.opacity(0.14), color)
                        }
                        None => (content(0.06), content(0.6)),
                    };
                    div()
                        .id(format!("mongster-welcome-card-{}", profile.id))
                        .role(Role::Button)
                        .aria_label(profile.label())
                        .cursor_pointer()
                        .w(px(228.))
                        .rounded_lg()
                        .border_1()
                        .border_color(content(0.08))
                        .bg(content(0.02))
                        .px(px(12.))
                        .py(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .group("mongster-welcome-card")
                        .hover(|s| s.bg(content(0.05)).border_color(content(0.14)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| this.open_connection(&id, cx)),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                this.open_connection_menu(&menu_id, event.position, window, cx)
                            }),
                        )
                        .child(
                            div()
                                .size(px(28.))
                                .flex_shrink_0()
                                .rounded_md()
                                .bg(tile)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon("db-server", 14.).text_color(ink)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .text_color(content(0.9))
                                        .truncate()
                                        .child(profile.label()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(content(0.4))
                                        .truncate()
                                        .child(if connected {
                                            "Connected".to_owned()
                                        } else {
                                            profile.address()
                                        }),
                                ),
                        )
                        .when(connected, |card| {
                            card.child(
                                div()
                                    .size(px(7.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(Hsla::from(rgb(CONNECTED))),
                            )
                        })
                        .child(
                            // The card's menu, shown while the pointer is over it.
                            div()
                                .id(format!("mongster-welcome-card-menu-{}", profile.id))
                                .role(Role::Button)
                                .aria_label("Connection menu")
                                .size(px(22.))
                                .flex_shrink_0()
                                .rounded_md()
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(0.)
                                .group_hover("mongster-welcome-card", |s| s.opacity(1.))
                                .hover(|s| s.bg(content(0.12)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                        cx.stop_propagation();
                                        this.open_connection_menu(
                                            &button_id,
                                            event.position,
                                            window,
                                            cx,
                                        );
                                    }),
                                )
                                .child(icon("more-horizontal", 14.).text_color(content(0.6))),
                        )
                })),
        )
        .into_any_element()
}

/// The primary action: solid ink (or the picked accent), rounded, 12px.
pub(crate) fn primary_button(
    id: &'static str,
    label: &'static str,
    glyph: Option<&'static str>,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    primary_button_busy(id, label, glyph, false, on_click)
}

/// A primary button that, while `busy`, turns a spinner where its glyph
/// goes: Run and Find while a query is out.
pub(crate) fn primary_button_busy(
    id: &'static str,
    label: &'static str,
    glyph: Option<&'static str>,
    busy: bool,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let (fill, ink) = primary_action(true).unwrap_or((content(1.), background_base()));
    div()
        .id(id)
        .cursor_pointer()
        .role(Role::Button)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(30.))
        .px(px(12.))
        .rounded_md()
        .bg(fill)
        .text_color(ink)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.opacity(0.88))
        .on_mouse_down(MouseButton::Left, on_click)
        .map(|d| {
            if busy {
                // The spinner in the button's own ink: the stock spinner keeps
                // the muted icon grey, which a dark fill swallows.
                d.child(crate::pulse::looping(
                    gpui::SharedString::from(format!("{id}-spinner")),
                    std::time::Duration::from_secs(1),
                    crate::pulse::Rate::Smooth,
                    move |delta| {
                        icon("loader", 13.).text_color(ink).with_transformation(
                            gpui::Transformation::rotate(gpui::percentage(delta)),
                        )
                    },
                ))
            } else {
                d.when_some(glyph, |d, glyph| d.child(icon(glyph, 13.).text_color(ink)))
            }
        })
        .child(label)
}

/// The quiet action: a hairline frame.
pub(crate) fn quiet_button(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .cursor_pointer()
        .role(Role::Button)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(30.))
        .px(px(12.))
        .rounded_md()
        .border_1()
        .border_color(content(0.1))
        .text_size(px(12.))
        .text_color(content(0.7))
        .hover(|s| s.bg(content(0.06)).text_color(content(1.)))
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label)
}

/// Mongster's blob alone, without the icon's plate, in the theme's ink:
/// white on a dark page, near black on a light one.
pub(crate) fn logo(size: f32) -> AnyElement {
    gpui::svg()
        .path("mongster-glyph")
        .size(px(size))
        .flex_shrink_0()
        .text_color(content(0.92))
        .into_any_element()
}
