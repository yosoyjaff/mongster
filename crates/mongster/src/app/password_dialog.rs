//! The password a connection asks for when it has none saved: the user
//! chose not to save it, or the system has no secret store.
use crate::input::{Input, Submitted};
use crate::modal;
use crate::theme::*;
use gpui::{
    Context, Entity, EventEmitter, Focusable, Render, Subscription, Window, div, prelude::*, px,
};
use zeroize::Zeroizing;

pub(crate) enum PasswordEvent {
    /// Connect with this password, and keep it in the secret store if
    /// `save` is set.
    Connect {
        password: Zeroizing<String>,
        save: bool,
    },
    Dismiss,
}

impl EventEmitter<PasswordEvent> for PasswordDialog {}

pub(crate) struct PasswordDialog {
    /// The connection, as the rail names it.
    label: String,
    username: String,
    password: Entity<Input>,
    save: bool,
    _subscriptions: Vec<Subscription>,
}

impl PasswordDialog {
    pub(crate) fn new(
        label: String,
        username: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let password = cx.new(|cx| {
            let mut input = Input::field("Password", "Password", content(0.35), cx);
            input.set_secret(true);
            input
        });
        window.focus(&password.focus_handle(cx), cx);
        let subscriptions =
            vec![cx.subscribe(&password, |this, _, _: &Submitted, cx| this.connect(cx))];
        Self {
            label,
            username,
            password,
            save: false,
            _subscriptions: subscriptions,
        }
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let password = Zeroizing::new(self.password.read(cx).content.to_string());
        // The field is cleared: the password leaves the form as it is used.
        self.password
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        cx.emit(PasswordEvent::Connect {
            password,
            save: self.save && super::secrets::available(),
        });
    }
}

impl Render for PasswordDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can_save = super::secrets::available();
        modal::card().w(px(400.)).child(
            modal::card_body()
                .gap(px(12.))
                .child(modal::title("Password"))
                .child(modal::body(format!(
                    "{} needs the password of {}.",
                    self.label, self.username
                )))
                .child(
                    div()
                        .h(px(32.))
                        .px(px(10.))
                        .rounded_md()
                        .border_1()
                        .border_color(content(0.12))
                        .bg(content(0.04))
                        .flex()
                        .items_center()
                        .child(self.password.clone()),
                )
                .when(can_save, |d| {
                    d.child(
                        div()
                            .id("mongster-password-save")
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(content(0.7))
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(content(0.3))
                                    .when(self.save, |d| d.bg(picked_accent())),
                            )
                            .child(if super::vault::enabled() {
                                "Save it, sealed with the master password"
                            } else {
                                "Save in the system's keychain"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save = !this.save;
                                cx.notify();
                            })),
                    )
                })
                .child(
                    modal::actions()
                        .mt(px(4.))
                        .child(
                            modal::ghost_button("mongster-password-cancel", "Cancel")
                                .cursor_pointer()
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(PasswordEvent::Dismiss)),
                                ),
                        )
                        .child(
                            modal::primary_button("mongster-password-connect", "Connect")
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
                        ),
                ),
        )
    }
}
