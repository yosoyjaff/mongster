//! The app's wiring of [`crate::update`]: who checks, when, and where the
//! answer shows up.
//!
//! * A quiet check runs a few seconds after launch, once the first window is
//!   up, on the background executor: the window never waits for the network.
//! * What it finds is a notice in the bottom-right corner of each window
//!   ([`UpdateNotice`]): **Update** while a release is available, **Restart**
//!   once it is installed.
//! * Settings → About shows the same state with the same buttons
//!   ([`UpdatePanel`]), and a manual **Check for updates**.
//!
//! A failed *startup* check stays silent (an offline launch is not news); a
//! failed install, which the user asked for, says what happened.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, FontWeight, Global, IntoElement, Render, Subscription,
    Window, div, prelude::*, px,
};

use crate::modal;
use crate::theme::*;
use crate::update::github::GithubSource;
use crate::update::{UpdateEvent, UpdatePhase, UpdateState, install};

/// How long after launch the first check waits: long enough for the first
/// window to have drawn and settled.
const STARTUP_DELAY: Duration = Duration::from_secs(4);

struct Updater {
    state: Entity<UpdateState>,
    /// Whether the user is waiting on the current check or install, which
    /// decides whether a failure is worth a notice.
    asked: bool,
    /// The notice was closed; the next phase opens it again.
    dismissed: bool,
    _events: Subscription,
}

impl Global for Updater {}

/// Installs the update state. Once, at startup.
pub(crate) fn init(cx: &mut App) {
    // The copy the last update moved aside was held open by the process that
    // ran it; this one is free to remove it.
    install::remove_leftovers();
    let source = Arc::new(GithubSource::new(env!("CARGO_PKG_REPOSITORY")));
    let state = cx.new(|_| UpdateState::new(env!("CARGO_PKG_VERSION"), Some(source)));
    // Each new phase is news again, even after the last notice was closed.
    let events = cx.subscribe(&state, |_, _: &UpdateEvent, cx| {
        cx.global_mut::<Updater>().dismissed = false;
    });
    cx.set_global(Updater {
        state,
        asked: false,
        dismissed: false,
        _events: events,
    });
}

/// The quiet check after launch. Call once the window is open.
pub(crate) fn check_after_launch(cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(STARTUP_DELAY).await;
        cx.update(|cx| check(false, cx));
    })
    .detach();
}

fn update_state(cx: &App) -> Entity<UpdateState> {
    cx.global::<Updater>().state.clone()
}

fn check(asked: bool, cx: &mut App) {
    cx.global_mut::<Updater>().asked = asked;
    update_state(cx).update(cx, |state, cx| state.check(cx));
}

fn install(cx: &mut App) {
    cx.global_mut::<Updater>().asked = true;
    update_state(cx).update(cx, |state, cx| state.install(cx));
}

fn restart(cx: &mut App) {
    update_state(cx).update(cx, |state, cx| state.restart(cx));
}

fn dismiss(cx: &mut App) {
    cx.global_mut::<Updater>().dismissed = true;
    cx.refresh_windows();
}

/// The bottom-right notice of a window. Renders nothing while there is
/// nothing to say.
pub(crate) struct UpdateNotice {
    _observe: Subscription,
}

impl UpdateNotice {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&update_state(cx), |_, _, cx| cx.notify());
        Self { _observe: observe }
    }
}

impl Render for UpdateNotice {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let updater = cx.global::<Updater>();
        let (asked, dismissed) = (updater.asked, updater.dismissed);
        let state = update_state(cx);
        let (phase, can_install) = {
            let state = state.read(cx);
            (state.phase().clone(), state.can_install())
        };
        let (title, body, action) = match phase {
            UpdatePhase::Available { version, notes } => (
                "Update available".to_owned(),
                format!("Mongster {version} is ready to install."),
                if can_install {
                    Some(
                        modal::primary_button("mongster-update-install", "Update")
                            .on_click(|_, _, cx| install(cx))
                            .into_any_element(),
                    )
                } else {
                    // A development build, or one installed where Mongster
                    // cannot write: the release page has the new version.
                    notes.map(|notes| {
                        modal::primary_button("mongster-update-release", "View release")
                            .on_click(move |_, _, cx| cx.open_url(&notes))
                            .into_any_element()
                    })
                },
            ),
            UpdatePhase::Installing { version } => (
                format!("Installing Mongster {version}…"),
                "It downloads in the background; keep working.".to_owned(),
                None,
            ),
            UpdatePhase::ReadyToRestart { version } => (
                "Update installed".to_owned(),
                format!("Restart Mongster to use version {version}."),
                Some(
                    modal::primary_button("mongster-update-restart", "Restart")
                        .on_click(|_, _, cx| restart(cx))
                        .into_any_element(),
                ),
            ),
            UpdatePhase::Failed(error) if asked => {
                ("Update failed".to_owned(), error.to_string(), None)
            }
            UpdatePhase::Idle
            | UpdatePhase::Checking
            | UpdatePhase::UpToDate
            | UpdatePhase::Failed(_) => return div().into_any_element(),
        };
        if dismissed {
            return div().into_any_element();
        }
        div()
            .absolute()
            .bottom(px(16.))
            .right(px(16.))
            .child(
                modal::card().w(px(320.)).child(
                    div()
                        .relative()
                        .p(px(16.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .id("mongster-update-dismiss")
                                        .flex_shrink_0()
                                        .size(px(20.))
                                        .rounded(px(6.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(content(0.07)))
                                        .child(icon("close", 12.).text_color(content(0.5)))
                                        .on_click(|_, _, cx| dismiss(cx)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.6))
                                .child(body),
                        )
                        .children(
                            action
                                .map(|action| div().mt(px(8.)).flex().justify_end().child(action)),
                        ),
                ),
            )
            .into_any_element()
    }
}

/// Settings → About's update row: where things stand, and the one thing to
/// do about it.
pub(crate) struct UpdatePanel {
    _observe: Subscription,
}

impl UpdatePanel {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&update_state(cx), |_, _, cx| cx.notify());
        Self { _observe: observe }
    }
}

impl Render for UpdatePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = update_state(cx);
        let (phase, summary, can_install) = {
            let state = state.read(cx);
            (
                state.phase().clone(),
                state.summary(cx),
                state.can_install(),
            )
        };
        let busy = |label: &'static str| {
            modal::ghost_button("mongster-update-busy", label)
                .opacity(0.5)
                .into_any_element()
        };
        let control = match &phase {
            UpdatePhase::Checking => busy("Checking…"),
            UpdatePhase::Installing { .. } => busy("Installing…"),
            UpdatePhase::Available { .. } if can_install => {
                modal::primary_button("mongster-settings-update-install", "Update")
                    .on_click(|_, _, cx| install(cx))
                    .into_any_element()
            }
            UpdatePhase::Available { notes, .. } => match notes.clone() {
                Some(notes) => {
                    modal::primary_button("mongster-settings-update-release", "View release")
                        .on_click(move |_, _, cx| cx.open_url(&notes))
                        .into_any_element()
                }
                None => busy("View release"),
            },
            UpdatePhase::ReadyToRestart { .. } => {
                modal::primary_button("mongster-settings-update-restart", "Restart")
                    .on_click(|_, _, cx| restart(cx))
                    .into_any_element()
            }
            UpdatePhase::Idle | UpdatePhase::UpToDate | UpdatePhase::Failed(_) => {
                modal::ghost_button("mongster-settings-update-check", "Check for updates")
                    .on_click(|_, _, cx| check(true, cx))
                    .into_any_element()
            }
        };
        let tone = match phase {
            UpdatePhase::Failed(_) => gpui::hsla(0., 0.66, 0.6, 1.),
            UpdatePhase::Available { .. } | UpdatePhase::ReadyToRestart { .. } => content(1.),
            _ => content(0.55),
        };
        div()
            .flex()
            .items_center()
            .gap(px(24.))
            .px(px(16.))
            .py(px(10.))
            .border_t_1()
            .border_color(content(0.05))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(tone)
                    .child(summary),
            )
            .child(div().flex_none().child(control))
    }
}
