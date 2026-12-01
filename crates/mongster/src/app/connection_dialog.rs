//! The connection dialog: the form Compass opens for a new or saved
//! connection, painted with the theme's tokens.
use crate::input::Input;
use crate::modal;
use crate::theme::*;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FontWeight, Hsla, PathPromptOptions, Role,
    SharedString, Window, div, prelude::*, px, rgb,
};

use super::log::{self, Level};
use super::profiles::{Auth, ConnectionProfile, General, Tls};
use super::{mongo, secrets, vault};

/// What the dialog asks the shell to do.
pub(crate) enum ConnectionDialogEvent {
    /// Connect to the server now.
    Connect(ConnectionProfile),
    /// Keep the connection for later.
    Save(ConnectionProfile),
    /// Close without keeping anything.
    Dismiss,
}

impl EventEmitter<ConnectionDialogEvent> for ConnectionDialog {}

/// How the last Test went.
enum TestState {
    Running,
    Passed(String),
    Failed(String),
}

/// The palette the sidebar paints a connection's dot with.
const COLORS: [u32; 8] = [
    0x4DA3F5, 0x57C7A4, 0xE3B341, 0xE06C75, 0xB48EAD, 0xDB6D28, 0x8AB4F8, 0x9CDCFE,
];

pub(crate) struct ConnectionDialog {
    uri: Entity<Input>,
    name: Entity<Input>,
    username: Entity<Input>,
    password: Entity<Input>,
    auth_source: Entity<Input>,
    replica_set: Entity<Input>,
    read_preference: Entity<Input>,
    app_name: Entity<Input>,
    ca_file: Entity<Input>,
    cert_key_file: Entity<Input>,
    /// The authentication mechanism, one of `profiles::MECHANISMS`.
    mechanism: String,
    favorite: bool,
    tls_enabled: bool,
    allow_invalid_certificates: bool,
    direct_connection: bool,
    color: Option<u32>,
    advanced: bool,
    error: Option<String>,
    /// The id of the profile being edited, if any.
    editing: Option<String>,
    /// Whether the password goes to the OS secret store, or is asked for.
    save_password: bool,
    /// The last Test's outcome, and which Test it was, so a slow answer to
    /// an older one is dropped.
    test: Option<TestState>,
    tests: usize,
    /// The open tab of Advanced Connection Options.
    tab: Tab,
    /// Whether the connection string can be typed in. A saved connection
    /// shows it read-only until Edit Connection String is on.
    edit_uri: bool,
    /// The header: the connection's name, or New Connection.
    title: String,
}

impl ConnectionDialog {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| {
            let mut input = Input::field("Password", "", content(0.35), cx);
            input.set_secret(true);
            input
        });
        let mut field = |label: &'static str, placeholder: &'static str| {
            cx.new(|cx| Input::field(label, placeholder, content(0.35), cx))
        };
        Self {
            uri: field("Connection String", "mongodb://localhost:27017"),
            name: field("Name", "My cluster"),
            username: field("Username", "admin"),
            password,
            auth_source: field("Authentication Database", "admin"),
            replica_set: field("Replica Set", ""),
            read_preference: field("Read Preference", "primary"),
            app_name: field("App Name", "Mongster"),
            ca_file: field("CA file", "/path/to/ca.pem"),
            cert_key_file: field("Client certificate", "/path/to/client.pem"),
            mechanism: String::new(),
            favorite: false,
            tls_enabled: false,
            allow_invalid_certificates: false,
            direct_connection: false,
            color: None,
            advanced: false,
            error: None,
            editing: None,
            save_password: true,
            test: None,
            tests: 0,
            tab: Tab::General,
            edit_uri: true,
            title: "New Connection".into(),
        }
    }

    /// Fills the form from a saved profile, for editing it.
    pub(crate) fn edit(profile: &ConnectionProfile, cx: &mut Context<Self>) -> Self {
        let mut dialog = Self::new(cx);
        let uri = profile.uri.clone();
        dialog.uri.update(cx, |input, cx| input.set_text(uri, cx));
        let name = profile.name.clone();
        dialog.name.update(cx, |input, cx| input.set_text(name, cx));
        // The saved password comes from the secret store once the dialog is
        // open (`show_saved_password`); left empty, it stays as it is.
        let username = profile.auth.username.clone();
        let auth_source = profile.auth.auth_source.clone();
        dialog
            .username
            .update(cx, |input, cx| input.set_text(username, cx));
        dialog
            .auth_source
            .update(cx, |input, cx| input.set_text(auth_source, cx));
        let replica_set = profile.general.replica_set.clone();
        let read_preference = profile.general.read_preference.clone();
        let app_name = profile.general.app_name.clone();
        dialog
            .replica_set
            .update(cx, |input, cx| input.set_text(replica_set, cx));
        dialog
            .read_preference
            .update(cx, |input, cx| input.set_text(read_preference, cx));
        dialog
            .app_name
            .update(cx, |input, cx| input.set_text(app_name, cx));
        let (ca_file, cert_key_file) = (
            profile.tls.ca_file.clone(),
            profile.tls.cert_key_file.clone(),
        );
        dialog
            .ca_file
            .update(cx, |input, cx| input.set_text(ca_file, cx));
        dialog
            .cert_key_file
            .update(cx, |input, cx| input.set_text(cert_key_file, cx));
        dialog.mechanism = profile.auth.mechanism.clone();
        dialog.favorite = profile.favorite;
        dialog.tls_enabled = profile.tls.enabled;
        dialog.allow_invalid_certificates = profile.tls.allow_invalid_certificates;
        dialog.direct_connection = profile.general.direct_connection;
        dialog.color = profile.color;
        dialog.save_password = profile.auth.save_password;
        dialog.editing = Some(profile.id.clone());
        dialog.title = profile.label();
        dialog.edit_uri = false;
        dialog.uri.update(cx, |input, _| input.set_read_only(true));
        dialog
    }

    /// Puts the connection's saved password in its field, as Robo 3T shows
    /// it, where the eye button can reveal it. Something already typed there
    /// is kept.
    pub(crate) fn show_saved_password(
        &mut self,
        password: zeroize::Zeroizing<String>,
        cx: &mut Context<Self>,
    ) {
        if self.password.read(cx).content.is_empty() {
            let text = password.as_str().to_owned();
            self.password
                .update(cx, |input, cx| input.set_text(text, cx));
        }
    }

    /// Reads the form into a profile, or explains what is missing.
    fn profile(&self, cx: &App) -> Result<ConnectionProfile, String> {
        let uri = self.uri.read(cx).content.to_string();
        let parsed = super::profiles::parse_uri(&uri)?;
        let name = self.name.read(cx).content.to_string();
        let username = self.username.read(cx).content.to_string();
        let password = self.password.read(cx).content.to_string();
        let auth_source = self.auth_source.read(cx).content.to_string();
        let replica_set = self.replica_set.read(cx).content.to_string();
        let read_preference = self.read_preference.read(cx).content.to_string();
        let app_name = self.app_name.read(cx).content.to_string();
        let ca_file = self.ca_file.read(cx).content.trim().to_string();
        let cert_key_file = self.cert_key_file.read(cx).content.trim().to_string();
        for (what, path) in [
            ("CA file", &ca_file),
            ("client certificate", &cert_key_file),
        ] {
            if !path.is_empty() && !std::path::Path::new(path).is_file() {
                return Err(format!("The {what} {path} does not exist."));
            }
        }
        if self.mechanism == "MONGODB-X509"
            && cert_key_file.is_empty()
            && parsed.tls_cert_key_file.is_empty()
        {
            return Err(
                "X.509 logs in with a client certificate: choose its file under TLS.".into(),
            );
        }
        // What the form leaves empty, the pasted connection string gives.
        let or = |own: String, pasted: &str| {
            if own.trim().is_empty() {
                pasted.to_owned()
            } else {
                own
            }
        };
        Ok(ConnectionProfile {
            id: self.editing.clone().unwrap_or_else(super::profiles::new_id),
            name: name.trim().to_owned(),
            uri: parsed.without_credentials(),
            color: self.color,
            favorite: self.favorite,
            auth: Auth {
                username: if username.is_empty() {
                    parsed.username.clone()
                } else {
                    username
                },
                password: if password.is_empty() {
                    parsed.password.clone()
                } else {
                    password
                },
                auth_source: if auth_source.is_empty() {
                    parsed.auth_source.clone()
                } else {
                    auth_source
                },
                mechanism: or(self.mechanism.clone(), &parsed.auth_mechanism),
                save_password: self.save_password,
            },
            tls: Tls {
                enabled: self.tls_enabled || parsed.tls,
                allow_invalid_certificates: self.allow_invalid_certificates
                    || parsed.tls_allow_invalid_certificates,
                ca_file: or(ca_file, &parsed.tls_ca_file),
                cert_key_file: or(cert_key_file, &parsed.tls_cert_key_file),
            },
            general: General {
                read_preference: or(read_preference, &parsed.read_preference),
                replica_set: or(replica_set, &parsed.replica_set),
                direct_connection: self.direct_connection || parsed.direct_connection,
                app_name: or(app_name, &parsed.app_name),
            },
            last_used: None,
        })
    }

    /// Picks a PEM file for the CA or the client certificate field.
    fn choose_file(&mut self, client: bool, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = prompt.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let input = if client {
                    this.cert_key_file.clone()
                } else {
                    this.ca_file.clone()
                };
                input.update(cx, |input, cx| {
                    input.set_text(path.display().to_string(), cx)
                });
                if !this.tls_enabled {
                    this.tls_enabled = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Connects with what the form says, without saving it, and reports
    /// whether the server answered. A saved connection left with an empty
    /// password field tests with its saved one.
    fn test_connection(&mut self, cx: &mut Context<Self>) {
        let profile = match self.profile(cx) {
            Ok(profile) => profile,
            Err(error) => {
                self.test = Some(TestState::Failed(error));
                cx.notify();
                return;
            }
        };
        let session = (!profile.auth.password.is_empty())
            .then(|| zeroize::Zeroizing::new(profile.auth.password.clone()));
        let needs_password = profile.auth.needs_password();
        let saved = self
            .editing
            .clone()
            .filter(|_| session.is_none() && needs_password && profile.auth.save_password);
        if saved.is_some() && vault::locked() {
            self.test = Some(TestState::Failed(
                "Type the password, or unlock the master password, to test.".into(),
            ));
            cx.notify();
            return;
        }
        self.tests += 1;
        let attempt = self.tests;
        self.test = Some(TestState::Running);
        let uri = profile.connection_string();
        let task = cx.background_executor().spawn(async move {
            let password =
                session.or_else(|| saved.and_then(|id| secrets::load(&id).ok().flatten()));
            if needs_password && password.is_none() {
                return Err(mongo::ConnectError {
                    summary: "Type the password to test.".into(),
                    detail: String::new(),
                });
            }
            // The client is dropped here: a test leaves nothing open.
            mongo::connect(&uri, password).map(|(_, databases)| databases.len())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.tests != attempt {
                    return;
                }
                this.test = Some(match result {
                    Ok(count) => TestState::Passed(format!(
                        "Connected · {count} database{}",
                        if count == 1 { "" } else { "s" }
                    )),
                    Err(error) => {
                        if !error.detail.is_empty() {
                            log::log(cx, Level::Error, format!("test: {}", error.detail));
                        }
                        TestState::Failed(error.summary)
                    }
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn submit(&mut self, connect: bool, cx: &mut Context<Self>) {
        match self.profile(cx) {
            Ok(profile) => {
                self.error = None;
                cx.emit(if connect {
                    ConnectionDialogEvent::Connect(profile)
                } else {
                    ConnectionDialogEvent::Save(profile)
                });
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }
}

/// A labelled field: the caption above an input, in the shared field treatment.
fn field(label: &'static str, input: Entity<Input>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(caption(label))
        .child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(content(0.1))
                .bg(content(0.05))
                .px(px(10.))
                .py(px(6.))
                .child(input),
        )
}

/// A file path field with a Choose… button and a hint under it.
fn file_field(
    label: &'static str,
    hint: &'static str,
    input: Entity<Input>,
    id: &'static str,
    choose: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(12.))
                .text_color(content(0.5))
                .child(label),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .rounded_lg()
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.05))
                        .px(px(10.))
                        .py(px(6.))
                        .child(input),
                )
                .child(modal::ghost_button(id, "Choose…").on_click(choose)),
        )
        .child(
            div()
                .text_size(px(11.))
                .text_color(content(0.4))
                .child(hint),
        )
}

/// A switch, with its caption on the left.
fn switch(
    label: &'static str,
    on: bool,
    id: &'static str,
    cx: &mut Context<ConnectionDialog>,
    change: fn(&mut ConnectionDialog, &mut Context<ConnectionDialog>),
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(
            div()
                .text_size(px(13.))
                .text_color(content(0.8))
                .child(label),
        )
        .child(
            div()
                .id(SharedString::from(format!("toggle-{id}")))
                .role(Role::Switch)
                .aria_label(label)
                .aria_toggled(if on {
                    gpui::Toggled::True
                } else {
                    gpui::Toggled::False
                })
                .relative()
                .h(px(20.))
                .w(px(36.))
                .flex_shrink_0()
                .rounded_full()
                .bg(if on { accent_color() } else { content(0.2) })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| change(this, cx)))
                .child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .left(px(if on { 18. } else { 2. }))
                        .size(px(16.))
                        .rounded_full()
                        .bg(if on { on_accent() } else { white(1.) }),
                ),
        )
}

/// The colour a connection's dot takes.
fn color_swatch(
    color: u32,
    selected: bool,
    index: usize,
    cx: &mut Context<ConnectionDialog>,
) -> impl IntoElement {
    div()
        .id(("mongster-color", index))
        .size(px(16.))
        .rounded_full()
        .cursor_pointer()
        .bg(Hsla::from(rgb(color)))
        .border_2()
        .border_color(if selected { content(0.9) } else { content(0.) })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.color = Some(color);
            cx.notify();
        }))
}

/// The first swatch: no colour, a ring crossed by a line.
fn no_color(selected: bool, cx: &mut Context<ConnectionDialog>) -> impl IntoElement {
    div()
        .id("mongster-color-none")
        .size(px(16.))
        .rounded_full()
        .cursor_pointer()
        .border_1()
        .border_color(content(if selected { 0.9 } else { 0.35 }))
        .flex()
        .items_center()
        .justify_center()
        .child(icon("minus", 12.).text_color(content(0.5)))
        .on_click(cx.listener(|this, _, _, cx| {
            this.color = None;
            cx.notify();
        }))
}

/// The tabs of Advanced Connection Options.
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    General,
    Authentication,
    Tls,
}

/// How the user logs in, as Compass's method tiles group the mechanisms:
/// SCRAM's variants all live under Username/Password.
#[derive(Clone, Copy, PartialEq)]
enum Method {
    Password,
    X509,
    Ldap,
}

fn method_of(mechanism: &str) -> Method {
    match mechanism {
        "MONGODB-X509" => Method::X509,
        "PLAIN" => Method::Ldap,
        _ => Method::Password,
    }
}

/// Whether every host of a connection string is this machine, where a
/// connection without TLS is not worth a warning.
fn local_only(uri: &str) -> bool {
    super::profiles::parse_uri(uri).is_ok_and(|parsed| {
        !parsed.hosts.is_empty()
            && parsed.hosts.iter().all(|host| {
                let host = host.to_ascii_lowercase();
                host.starts_with("localhost")
                    || host.starts_with("127.")
                    || host.starts_with("[::1]")
            })
    })
}

impl ConnectionDialog {
    /// Advanced Connection Options' tab strip.
    fn tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .gap(px(4.))
            .border_b_1()
            .border_color(content(0.08))
            .children(
                [
                    (Tab::General, "General"),
                    (Tab::Authentication, "Authentication"),
                    (Tab::Tls, "TLS/SSL"),
                ]
                .into_iter()
                .map(|(tab, label)| {
                    let on = self.tab == tab;
                    div()
                        .id(SharedString::from(format!(
                            "mongster-connection-tab-{label}"
                        )))
                        .role(Role::Tab)
                        .px(px(12.))
                        .pt(px(8.))
                        .pb(px(7.))
                        .border_b_2()
                        .border_color(if on { accent_color() } else { content(0.) })
                        .text_size(px(13.))
                        .cursor_pointer()
                        .map(|d| {
                            if on {
                                d.font_weight(FontWeight::SEMIBOLD).text_color(content(1.))
                            } else {
                                d.text_color(content(0.55))
                                    .hover(|s| s.text_color(content(0.85)))
                            }
                        })
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.tab = tab;
                            cx.notify();
                        }))
                }),
            )
    }

    /// The authentication method, as Compass's tiles.
    fn methods(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = method_of(&self.mechanism);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(caption("Authentication Method"))
            .child(
                div().flex().flex_wrap().gap(px(8.)).children(
                    [
                        (Method::Password, "Username/Password", ""),
                        (Method::X509, "X.509", "MONGODB-X509"),
                        (Method::Ldap, "LDAP", "PLAIN"),
                    ]
                    .into_iter()
                    .map(|(method, label, mechanism)| {
                        let on = current == method;
                        div()
                            .id(SharedString::from(format!("mongster-method-{label}")))
                            .role(Role::Button)
                            .h(px(38.))
                            .px(px(14.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .cursor_pointer()
                            .map(|d| {
                                if on {
                                    d.border_2()
                                        .border_color(accent_color())
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(content(1.))
                                } else {
                                    d.border_1()
                                        .border_color(content(0.15))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(content(0.75))
                                        .hover(|s| s.bg(content(0.04)))
                                }
                            })
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                // Username/Password keeps a SCRAM variant
                                // already chosen.
                                if method_of(&this.mechanism) != method {
                                    this.mechanism = mechanism.to_owned();
                                }
                                cx.notify();
                            }))
                    }),
                ),
            )
    }

    /// Username/Password's mechanism: the server's default or a SCRAM
    /// variant, as pills.
    fn scram(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(caption("Authentication Mechanism"))
            .child(
                div().flex().items_center().gap(px(2.)).children(
                    super::profiles::MECHANISMS
                        .iter()
                        .filter(|(value, _)| method_of(value) == Method::Password)
                        .map(|(value, text)| {
                            let on = self.mechanism == *value;
                            div()
                                .id(SharedString::from(format!("mongster-mechanism-{text}")))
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
                                .child(*text)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mechanism = value.to_string();
                                    cx.notify();
                                }))
                        }),
                ),
            )
    }

    /// The fields of the open tab.
    fn tab_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let page = div().flex().flex_col().gap(px(14.)).pt(px(4.));
        match self.tab {
            Tab::General => page
                .child(switch(
                    "Direct connection",
                    self.direct_connection,
                    "mongster-direct",
                    cx,
                    |this, cx| {
                        this.direct_connection = !this.direct_connection;
                        cx.notify();
                    },
                ))
                .child(field("Replica Set", self.replica_set.clone()))
                .child(field("Read Preference", self.read_preference.clone()))
                .child(field("App Name", self.app_name.clone()))
                .into_any_element(),
            Tab::Authentication => {
                let method = method_of(&self.mechanism);
                page.child(self.methods(cx))
                    .child(field("Username", self.username.clone()))
                    .when(method == Method::X509, |d| {
                        d.child(hint(
                            "X.509 logs in with the client certificate chosen under TLS/SSL; the username is optional.",
                        ))
                    })
                    .when(method != Method::X509, |d| {
                        d.child(field("Password", self.password.clone()))
                            .when(self.editing.is_some(), |d| {
                                d.child(
                                    hint("Leave it empty to keep the saved password.")
                                        .mt(px(-8.)),
                                )
                            })
                            .child(switch(
                                "Save password",
                                self.save_password,
                                "mongster-save-password",
                                cx,
                                |this, cx| {
                                    this.save_password = !this.save_password;
                                    cx.notify();
                                },
                            ))
                            .child(
                                hint(if !super::secrets::available() {
                                    "This system has no secret store: the password is asked for each time you connect."
                                } else if self.save_password && super::vault::enabled() {
                                    "Kept in Mongster's file, sealed with the master password."
                                } else if self.save_password {
                                    "Kept in the system's keychain, not in Mongster's files."
                                } else {
                                    "Asked for each time you connect."
                                })
                                .mt(px(-8.)),
                            )
                            .child(field("Authentication Database", self.auth_source.clone()))
                    })
                    .when(method == Method::Password, |d| d.child(self.scram(cx)))
                    .into_any_element()
            }
            Tab::Tls => page
                .child(switch(
                    "Use TLS",
                    self.tls_enabled,
                    "mongster-tls",
                    cx,
                    |this, cx| {
                        this.tls_enabled = !this.tls_enabled;
                        cx.notify();
                    },
                ))
                .child(file_field(
                    "CA file",
                    "When the server's certificate is not signed by an authority the system trusts.",
                    self.ca_file.clone(),
                    "mongster-ca-file",
                    cx.listener(|this, _, _, cx| this.choose_file(false, cx)),
                ))
                .child(file_field(
                    "Client certificate",
                    "The certificate and its key in one PEM file, for servers that ask for one and for X.509.",
                    self.cert_key_file.clone(),
                    "mongster-cert-file",
                    cx.listener(|this, _, _, cx| this.choose_file(true, cx)),
                ))
                .child(switch(
                    "Allow invalid certificates",
                    self.allow_invalid_certificates,
                    "mongster-tls-invalid",
                    cx,
                    |this, cx| {
                        this.allow_invalid_certificates = !this.allow_invalid_certificates;
                        cx.notify();
                    },
                ))
                .into_any_element(),
        }
    }

    /// The notes over the footer: TLS off on a remote server, what is wrong
    /// with the form, and how the last Test went.
    fn banners(&self, cx: &App) -> Vec<AnyElement> {
        let mut banners = Vec::new();
        let uri = self.uri.read(cx).content.to_string();
        let tls = self.tls_enabled || uri.contains("tls=true") || uri.contains("ssl=true");
        if !tls && !uri.trim().is_empty() && !local_only(&uri) {
            banners.push(banner(
                Tone::Warning,
                "TLS/SSL is disabled. If possible, enable TLS/SSL to avoid security vulnerabilities.",
            ));
        }
        if let Some(error) = &self.error {
            banners.push(banner(Tone::Error, error));
        }
        match &self.test {
            None => {}
            Some(TestState::Running) => banners.push(banner(Tone::Info, "Testing the connection…")),
            Some(TestState::Passed(text)) => banners.push(banner(Tone::Success, text)),
            Some(TestState::Failed(text)) => banners.push(banner(Tone::Error, text)),
        }
        banners
    }
}

/// A field's caption.
fn caption(text: &'static str) -> gpui::Div {
    div()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(content(0.65))
        .child(text)
}

/// Quiet text under a field.
fn hint(text: &'static str) -> gpui::Div {
    div()
        .text_size(px(11.))
        .line_height(px(15.))
        .text_color(content(0.45))
        .child(text)
}

/// A checkbox with its caption and a line explaining it.
fn checkbox(
    label: &'static str,
    detail: &'static str,
    on: bool,
    id: &'static str,
    cx: &mut Context<ConnectionDialog>,
    change: fn(&mut ConnectionDialog, &mut Context<ConnectionDialog>),
) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(label)
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .flex()
        .items_start()
        .gap(px(10.))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| change(this, cx)))
        .child(
            div()
                .mt(px(1.))
                .size(px(16.))
                .flex_shrink_0()
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .map(|d| {
                    if on {
                        d.bg(accent_color())
                            .child(icon("check", 12.).text_color(on_accent()))
                    } else {
                        d.border_1().border_color(content(0.35))
                    }
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.9))
                        .child(label),
                )
                .child(hint(detail)),
        )
}

#[derive(Clone, Copy)]
enum Tone {
    Info,
    Success,
    Warning,
    Error,
}

/// A note over the footer: a coloured edge and icon on a faint wash.
fn banner(tone: Tone, text: &str) -> AnyElement {
    let (color, glyph): (Hsla, &'static str) = match tone {
        Tone::Info => (content(0.6), "info-circle"),
        Tone::Success => (rgb(0x57C7A4).into(), "check-circle"),
        Tone::Warning => (rgb(0xE3B341).into(), "circle-alert"),
        Tone::Error => (rgb(0xE06C75).into(), "circle-alert"),
    };
    div()
        .flex()
        .items_start()
        .gap(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_l_4()
        .border_color(color.opacity(0.45))
        .bg(color.opacity(0.08))
        .px(px(12.))
        .py(px(9.))
        .child(icon(glyph, 15.).mt(px(1.)).text_color(color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(content(0.85))
                .child(text.to_owned()),
        )
        .into_any_element()
}

impl Render for ConnectionDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let banners = self.banners(cx);
        let editing = self.editing.is_some();

        modal::card()
            .w(px(620.))
            .max_h(px(740.))
            .overflow_hidden()
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .max_h(px(740.))
                    .child(
                        // Header: the connection's name, and a close button.
                        div()
                            .px(px(24.))
                            .pt(px(22.))
                            .pb(px(16.))
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .min_w_0()
                                    .child(modal::title(self.title.clone()))
                                    .child(modal::body("Manage your connection settings")),
                            )
                            .child(
                                div()
                                    .id("mongster-connection-close")
                                    .flex_shrink_0()
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(content(0.07)))
                                    .child(icon("close", 14.).text_color(content(0.6)))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(ConnectionDialogEvent::Dismiss)
                                    })),
                            ),
                    )
                    .child(
                        // The body scrolls; the notes and the footer stay put.
                        div()
                            .id("mongster-dialog-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(24.))
                            .pb(px(18.))
                            .flex()
                            .items_start()
                            .gap(px(20.))
                            .child(
                                // The form.
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(16.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(caption("URI"))
                                                    .when(editing, |d| {
                                                        d.child(switch(
                                                            "Edit Connection String",
                                                            self.edit_uri,
                                                            "mongster-edit-uri",
                                                            cx,
                                                            |this, cx| {
                                                                this.edit_uri = !this.edit_uri;
                                                                let read_only = !this.edit_uri;
                                                                this.uri.update(cx, |input, cx| {
                                                                    input.set_read_only(read_only);
                                                                    cx.notify();
                                                                });
                                                                cx.notify();
                                                            },
                                                        ))
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .rounded_lg()
                                                    .border_1()
                                                    .border_color(content(0.1))
                                                    .bg(content(if self.edit_uri {
                                                        0.05
                                                    } else {
                                                        0.08
                                                    }))
                                                    .when(!self.edit_uri, |d| d.opacity(0.7))
                                                    .px(px(10.))
                                                    .py(px(8.))
                                                    .child(self.uri.clone()),
                                            ),
                                    )
                                    .child(
                                        // Name and colour, side by side.
                                        div()
                                            .flex()
                                            .items_start()
                                            .gap(px(16.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(field("Name", self.name.clone())),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(6.))
                                                    .child(caption("Color"))
                                                    .child({
                                                        let mut swatches: Vec<AnyElement> =
                                                            vec![no_color(self.color.is_none(), cx)
                                                                .into_any_element()];
                                                        for (index, color) in
                                                            COLORS.iter().enumerate()
                                                        {
                                                            swatches.push(
                                                                color_swatch(
                                                                    *color,
                                                                    self.color == Some(*color),
                                                                    index,
                                                                    cx,
                                                                )
                                                                .into_any_element(),
                                                            );
                                                        }
                                                        div()
                                                            .h(px(32.))
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(8.))
                                                            .children(swatches)
                                                    }),
                                            ),
                                    )
                                    .child(checkbox(
                                        "Favorite this connection",
                                        "Favoriting a connection pins it to the top of your list of connections.",
                                        self.favorite,
                                        "mongster-favorite",
                                        cx,
                                        |this, cx| {
                                            this.favorite = !this.favorite;
                                            cx.notify();
                                        },
                                    ))
                                    .child(
                                        // Advanced Connection Options.
                                        div()
                                            .id("mongster-advanced-toggle")
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.advanced = !this.advanced;
                                                cx.notify();
                                            }))
                                            .child(
                                                icon(
                                                    if self.advanced {
                                                        "chevron-down"
                                                    } else {
                                                        "chevron-right"
                                                    },
                                                    14.,
                                                )
                                                .text_color(content(0.6)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(content(0.85))
                                                    .child("Advanced Connection Options"),
                                            ),
                                    )
                                    .when(self.advanced, |this| {
                                        this.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(14.))
                                                .child(self.tabs(cx))
                                                .child(self.tab_page(cx)),
                                        )
                                    }),
                            )
                    )
                    .child(
                        // The notes, then the buttons.
                        div()
                            .border_t_1()
                            .border_color(content(0.08))
                            .px(px(24.))
                            .pt(px(12.))
                            .pb(px(16.))
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .children(banners)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(modal::ghost_button("mongster-cancel", "Cancel").on_click(
                                        cx.listener(|_, _, _, cx| {
                                            cx.emit(ConnectionDialogEvent::Dismiss);
                                        }),
                                    ))
                                    .child(
                                        modal::ghost_button("mongster-test", "Test").on_click(
                                            cx.listener(|this, _, _, cx| this.test_connection(cx)),
                                        ),
                                    )
                                    .child(div().flex_1())
                                    .child(
                                        modal::ghost_button("mongster-save", "Save").on_click(
                                            cx.listener(|this, _, _, cx| this.submit(false, cx)),
                                        ),
                                    )
                                    .child(
                                        modal::primary_button("mongster-connect", "Save & Connect")
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.submit(true, cx)),
                                            ),
                                    ),
                            ),
                    ),
            )
    }
}
