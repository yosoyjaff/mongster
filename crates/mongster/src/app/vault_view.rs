//! The master password's screens: the dialog that unlocks Mongster, and
//! the Security page of Settings that sets, changes and removes it.
use super::secrets;
use super::store::Store;
use super::vault;
use crate::input::{Input, Submitted};
use crate::modal;
use crate::theme::*;
use gpui::{
    Context, Entity, EventEmitter, FontWeight, Render, SharedString, Subscription, Window, div,
    prelude::*, px, rgb,
};
use std::sync::{Arc, Mutex};

const ERROR: u32 = 0xE06C75;
const OK: u32 = 0x57C7A4;

fn secret_field<T: 'static>(label: &'static str, cx: &mut Context<T>) -> Entity<Input> {
    cx.new(|cx| {
        let mut input = Input::field(label, label, content(0.35), cx);
        input.set_secret(true);
        input
    })
}

fn boxed(input: &Entity<Input>) -> gpui::Div {
    div()
        .h(px(32.))
        .px(px(10.))
        .rounded_md()
        .border_1()
        .border_color(content(0.12))
        .bg(content(0.04))
        .flex()
        .items_center()
        .child(input.clone())
}

fn take(input: &Entity<Input>, cx: &mut gpui::App) -> zeroize::Zeroizing<String> {
    let text = zeroize::Zeroizing::new(input.read(cx).content.to_string());
    input.update(cx, |input, cx| input.set_text(String::new(), cx));
    text
}

// ---- Unlock ----

pub(crate) enum UnlockEvent {
    Unlocked,
    /// The master password was forgotten and removed with its passwords.
    Reset,
    /// Not now: saved passwords stay sealed.
    Dismiss,
}

impl EventEmitter<UnlockEvent> for UnlockDialog {}

/// Asks for the master password: at startup, after the idle lock, and
/// before a connection needs a saved password.
pub(crate) struct UnlockDialog {
    password: Entity<Input>,
    error: Option<String>,
    busy: bool,
    /// Showing the way out for a forgotten master password.
    forgot: bool,
    focus: bool,
    _submit: Subscription,
}

impl UnlockDialog {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let password = secret_field("Master password", cx);
        let submit = cx.subscribe(&password, |this, _, _: &Submitted, cx| this.unlock(cx));
        Self {
            password,
            error: None,
            busy: false,
            forgot: false,
            focus: true,
            _submit: submit,
        }
    }

    fn unlock(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let password = take(&self.password, cx);
        self.busy = true;
        self.error = None;
        cx.notify();
        // Argon2 takes a moment: off the UI thread.
        let task = cx
            .background_executor()
            .spawn(async move { vault::unlock(&password) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => cx.emit(UnlockEvent::Unlocked),
                    Err(error) => {
                        this.error = Some(error);
                        this.focus = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for UnlockDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus {
            self.focus = false;
            window.focus(
                &gpui::Focusable::focus_handle(self.password.read(cx), cx),
                cx,
            );
        }
        if self.forgot {
            return modal::card()
                .w(px(420.))
                .child(
                    modal::card_body()
                        .gap(px(12.))
                        .child(modal::title("Forgot the master password?"))
                        .child(modal::body(
                            "It cannot be recovered: it is not stored anywhere. Removing it also removes the passwords it protects; each connection asks for its password again the next time it opens.",
                        ))
                        .child(
                            modal::actions()
                                .child(
                                    modal::ghost_button("mongster-unlock-back", "Back")
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.forgot = false;
                                            this.focus = true;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    modal::danger_button("mongster-unlock-reset", "Remove it")
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            match vault::reset() {
                                                Ok(()) => cx.emit(UnlockEvent::Reset),
                                                Err(error) => this.error = Some(error),
                                            }
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .into_any_element();
        }
        modal::card()
            .w(px(400.))
            .child(
                modal::card_body()
                    .gap(px(12.))
                    .child(modal::title("Mongster is locked"))
                    .child(modal::body(
                        "Type the master password to use the saved passwords.",
                    ))
                    .child(boxed(&self.password))
                    .when_some(self.error.clone(), |d, error| {
                        d.child(div().text_size(px(12.)).text_color(rgb(ERROR)).child(error))
                    })
                    .child(
                        modal::actions()
                            .mt(px(4.))
                            .child(
                                modal::ghost_button("mongster-unlock-later", "Not now")
                                    .cursor_pointer()
                                    .on_click(
                                        cx.listener(|_, _, _, cx| cx.emit(UnlockEvent::Dismiss)),
                                    ),
                            )
                            .child(
                                modal::ghost_button("mongster-unlock-forgot", "Forgot it?")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.forgot = true;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                modal::primary_button(
                                    "mongster-unlock",
                                    if self.busy { "Unlocking…" } else { "Unlock" },
                                )
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.unlock(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }
}

// ---- Settings → Security ----

/// Settings' Security page: set the master password, lock, choose the idle
/// time, change or remove it.
pub(crate) struct SecurityPanel {
    store: Arc<Mutex<Store>>,
    current: Entity<Input>,
    new: Entity<Input>,
    confirm: Entity<Input>,
    status: Option<Result<String, String>>,
    busy: bool,
}

impl SecurityPanel {
    pub(crate) fn new(store: Arc<Mutex<Store>>, cx: &mut Context<Self>) -> Self {
        Self {
            store,
            current: secret_field("Current master password", cx),
            new: secret_field("New master password", cx),
            confirm: secret_field("Repeat it", cx),
            status: None,
            busy: false,
        }
    }

    /// Runs a vault change off the UI thread and shows how it went.
    fn work(
        &mut self,
        job: impl FnOnce() -> Result<String, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = None;
        cx.notify();
        let task = cx.background_executor().spawn(async move { job() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.status = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    fn new_password(&self, cx: &mut gpui::App) -> Result<zeroize::Zeroizing<String>, String> {
        let new = take(&self.new, cx);
        let confirm = take(&self.confirm, cx);
        if *new != *confirm {
            return Err("The two passwords differ.".into());
        }
        if new.chars().count() < vault::MIN_LENGTH {
            return Err(format!("Use at least {} characters.", vault::MIN_LENGTH));
        }
        Ok(new)
    }

    fn enable(&mut self, cx: &mut Context<Self>) {
        let new = match self.new_password(cx) {
            Ok(new) => new,
            Err(error) => {
                self.status = Some(Err(error));
                cx.notify();
                return;
            }
        };
        let ids: Vec<String> = self
            .store
            .lock()
            .map(|store| super::profiles::load(&store))
            .unwrap_or_default()
            .into_iter()
            .map(|p| p.id)
            .collect();
        self.work(
            move || {
                secrets::enable_master(&new, &ids).map(|()| {
                    "Set. Saved passwords are now sealed with it in Mongster's file.".into()
                })
            },
            cx,
        );
    }

    fn change(&mut self, cx: &mut Context<Self>) {
        let current = take(&self.current, cx);
        let new = match self.new_password(cx) {
            Ok(new) => new,
            Err(error) => {
                self.status = Some(Err(error));
                cx.notify();
                return;
            }
        };
        self.work(
            move || vault::change(&current, &new).map(|()| "Changed.".into()),
            cx,
        );
    }

    fn disable(&mut self, cx: &mut Context<Self>) {
        let current = take(&self.current, cx);
        self.work(
            move || {
                secrets::disable_master(&current).map(|lost| match lost {
                    0 => "Removed. Saved passwords are back in the system's keychain.".into(),
                    n => format!(
                        "Removed. {n} saved passwords had nowhere to go (no system keychain): those connections ask for theirs again."
                    ),
                })
            },
            cx,
        );
    }

    fn row(label: &'static str, hint: &'static str, control: impl IntoElement) -> gpui::Div {
        div()
            .flex()
            .items_start()
            .gap(px(24.))
            .px(px(16.))
            .py(px(14.))
            .border_t_1()
            .border_color(content(0.05))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(1.))
                            .child(label),
                    )
                    .child(
                        div()
                            .mt(px(4.))
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(content(0.45))
                            .child(hint),
                    ),
            )
            .child(div().flex_shrink_0().child(control))
    }

    fn card(title: &'static str, rows: Vec<gpui::AnyElement>) -> gpui::Div {
        div()
            .child(
                div()
                    .pb(px(10.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(1.))
                    .child(title),
            )
            .child(
                div()
                    .overflow_hidden()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.03))
                    .flex()
                    .flex_col()
                    // The first row has no rule above it.
                    .mt(px(-1.))
                    .children(rows),
            )
    }

    fn fields(&self, fields: &[&Entity<Input>]) -> gpui::Div {
        div()
            .w(px(260.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(fields.iter().map(|f| boxed(f)))
    }
}

impl Render for SecurityPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = vault::enabled();
        let keychain = secrets::system_store();
        let mut cards: Vec<gpui::AnyElement> = Vec::new();
        if !enabled {
            cards.push(
                Self::card(
                    "Master password",
                    vec![Self::row(
                        "Set a master password",
                        if keychain {
                            "Saved passwords move from the system's keychain into Mongster's file, sealed with it (Argon2id and ChaCha20-Poly1305). Mongster asks for it when it starts and after it sits idle."
                        } else {
                            "This system has no keychain, so passwords cannot be saved. With a master password they are saved in Mongster's file, sealed with it (Argon2id and ChaCha20-Poly1305)."
                        },
                        self.fields(&[&self.new, &self.confirm]).child(
                            modal::primary_button("mongster-vault-enable", "Set")
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.enable(cx))),
                        ),
                    )
                    .into_any_element()],
                )
                .into_any_element(),
            );
        } else {
            let minutes = vault::idle_minutes();
            let idle = div().flex().items_center().gap(px(2.)).children(
                [
                    (5u64, "5 min"),
                    (15, "15 min"),
                    (30, "30 min"),
                    (60, "1 hour"),
                    (0, "Never"),
                ]
                .map(|(value, text)| {
                    let on = minutes == value;
                    div()
                        .id(SharedString::from(format!("mongster-vault-idle-{value}")))
                        .h(px(26.))
                        .px(px(10.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .text_size(px(12.))
                        .cursor_pointer()
                        .map(|d| {
                            if on {
                                d.bg(content(0.1)).text_color(content(1.))
                            } else {
                                d.text_color(content(0.55)).hover(|s| s.bg(content(0.05)))
                            }
                        })
                        .child(text)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Err(error) = vault::set_idle_minutes(value) {
                                this.status = Some(Err(error));
                            }
                            cx.notify();
                        }))
                }),
            );
            cards.push(
                Self::card(
                    "Master password",
                    vec![
                        Self::row(
                            "Lock now",
                            "Saved passwords stay sealed until the master password is typed again; open connections stay open.",
                            modal::ghost_button("mongster-vault-lock", "Lock")
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    vault::lock();
                                    this.status = Some(Ok("Locked.".into()));
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                        Self::row(
                            "Lock when idle",
                            "Mongster locks after this long without a click or a key.",
                            idle,
                        )
                        .into_any_element(),
                        Self::row(
                            "Change it",
                            "Type the current one, then the new one twice.",
                            self.fields(&[&self.current, &self.new, &self.confirm]).child(
                                modal::ghost_button("mongster-vault-change", "Change")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| this.change(cx))),
                            ),
                        )
                        .into_any_element(),
                        Self::row(
                            "Remove it",
                            if keychain {
                                "Type the current one: saved passwords go back to the system's keychain."
                            } else {
                                "Type the current one. This system has no keychain: saved passwords are forgotten."
                            },
                            self.fields(&[&self.current]).child(
                                modal::danger_button("mongster-vault-disable", "Remove")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| this.disable(cx))),
                            ),
                        )
                        .into_any_element(),
                    ],
                )
                .into_any_element(),
            );
        }
        div()
            .id("mongster-security")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(32.))
            .py(px(28.))
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(720.))
                    .flex()
                    .flex_col()
                    .gap(px(24.))
                    .child(
                        div()
                            .child(
                                div()
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(1.))
                                    .child("Security"),
                            )
                            .child(
                                div()
                                    .mt(px(6.))
                                    .max_w(px(576.))
                                    .text_size(px(13.))
                                    .line_height(px(21.))
                                    .text_color(content(0.45))
                                    .child(if enabled {
                                        if vault::unlocked() {
                                            "A master password protects the saved passwords. Unlocked."
                                        } else {
                                            "A master password protects the saved passwords. Locked."
                                        }
                                    } else if keychain {
                                        "Saved passwords are in the system's keychain."
                                    } else {
                                        "This system has no keychain: passwords are asked for each time, unless a master password is set."
                                    }),
                            ),
                    )
                    .when(self.busy, |d| {
                        d.child(div().text_size(px(12.)).text_color(content(0.5)).child("Working…"))
                    })
                    .when_some(self.status.clone(), |d, status| {
                        d.child(match status {
                            Ok(text) => div().text_size(px(12.)).text_color(rgb(OK)).child(text),
                            Err(error) => div().text_size(px(12.)).text_color(rgb(ERROR)).child(error),
                        })
                    })
                    .children(cards),
            )
    }
}
