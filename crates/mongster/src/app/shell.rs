//! Mongster's window: the connections rail, the workspace tabs and the pages
//! behind them. It is the app's only shell.
//!
//! The chrome: a bar of tab plates, a quiet rail with
//! small caps section labels, hairline rules and a status bar at the bottom.
use super::store::Store;
use crate::input::{Changed, Input, Submitted};
use crate::modal;
use crate::theme::*;
use gpui::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, Hsla, MouseButton, Render, Role,
    Subscription, Window, div, prelude::*, px, rgb,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use super::bson_view;
use super::collection_view::{CollectionPage, CollectionView, Retargeted};
use super::connection_dialog::{ConnectionDialog, ConnectionDialogEvent};
use super::database_dialog::{DatabaseDialog, DatabaseEvent, NameKind};
use super::import;
use super::log::{self, Level};
use super::mongo;
use super::object_dialog::{ObjectDialog, ObjectEvent, ObjectKind, confirm_card};
use super::password_dialog::{PasswordDialog, PasswordEvent};
use super::profiles::{self, ConnectionProfile};
use super::secrets;
use super::settings::{self, AppSettings, Section};
use super::state::LiveState;
use super::vault;
use super::vault_view::{SecurityPanel, UnlockDialog, UnlockEvent};
use super::welcome::welcome;
use crate::popover::{Anchor, Menu, MenuAction, MenuEvent, MenuItem, menu_popover};
use gpui::{DragMoveEvent, FocusHandle, KeyDownEvent, MouseDownEvent, Pixels, Point, ScrollHandle};
use mongodb::bson::{Bson, Document};
use std::cell::RefCell;
use std::time::{Duration, Instant};

const RAIL_WIDTH: f32 = 240.;
/// How narrow and how wide the connections rail can be dragged.
const RAIL_MIN_WIDTH: f32 = 180.;
const RAIL_MAX_WIDTH: f32 = 480.;
/// Where the connections rail's width is kept between launches.
const RAIL_WIDTH_KEY: &str = "mongster.rail.width";
const PANE_HEADER_HEIGHT: f32 = 44.;
const TOP_BAR_HEIGHT: f32 = TITLE_BAR_HEIGHT;
/// A title tab's width.
const TAB_WIDTH: f32 = 180.;
/// How far each level of the rail's tree steps in.
/// The step between tree levels: small, so a collection stays close to
/// the rail's left edge while each level still sits right of its parent.
const INDENT: f32 = 8.;
/// A tree row's caret column and the gap after it (and between the row's
/// other parts).
const CARET: f32 = 12.;
const CARET_GAP: f32 = 5.;

/// What a workspace tab shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum WorkspaceTab {
    Welcome,
    /// A saved connection, by profile id.
    Connection(String),
    /// A collection, by profile id, database and collection, and which
    /// copy: 0 for the first tab of it, one more for each extra tab.
    Collection(String, String, String, u32),
    /// Every favorite query, of every collection.
    MyQueries,
}

/// The narrowest a pane gets when the divider beside it is dragged.
const MIN_PANE_WIDTH: f32 = 320.;

/// A pane of the workspace, side by side with the others: its own tabs,
/// the one on screen and its share of the width.
struct Pane {
    id: u64,
    tabs: Vec<WorkspaceTab>,
    active: usize,
    size: f32,
}

impl Pane {
    fn active_tab(&self) -> Option<&WorkspaceTab> {
        self.tabs.get(self.active)
    }

    /// The tabs its strip shows: Welcome is the home page, not a tab.
    fn shown_tabs(&self) -> usize {
        self.tabs
            .iter()
            .filter(|tab| **tab != WorkspaceTab::Welcome)
            .count()
    }
}

/// A title tab on its way to another pane or another place in a strip.
/// It is its own drag preview, drawn as a lifted tab.
#[derive(Clone)]
struct DraggedTab {
    /// The pane it left, by id.
    pane: u64,
    tab: WorkspaceTab,
    title: String,
    glyph: &'static str,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        title_tab_plate(true, false)
            .w(px(TAB_WIDTH))
            .pr(px(10.))
            .gap(px(8.))
            .bg(floating_fill())
            .border_1()
            .border_color(content(0.07))
            .text_color(content(1.))
            .child(icon(self.glyph, 14.).flex_shrink_0())
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(TITLE_TAB_TEXT_SIZE))
                    .child(self.title.clone()),
            )
    }
}

/// The divider after pane `0`, being dragged; the pointer is its preview.
#[derive(Clone)]
struct DraggedDivider(usize);

/// The connections rail's right edge, being dragged to resize it.
#[derive(Clone)]
struct DraggedRailEdge;

impl Render for DraggedRailEdge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

impl Render for DraggedDivider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

/// What a right-click in the rail landed on.
#[derive(Clone)]
enum RailTarget {
    /// A saved connection, by profile id.
    Connection(String),
    /// A query from My Queries, to run on one of the servers that hold its
    /// database.
    RunSaved(super::collection_view::SavedQuery),
    /// One of My Queries' selects.
    QueriesSelect(super::my_queries::Select),
    /// A database of a server.
    Database(String, String),
    Collection(String, String, String),
    /// An index of a collection: its spec, as `listIndexes` gives it.
    Index(String, String, String, Document),
    /// A database's functions folder.
    Functions(String, String),
    /// A stored function: its name and code.
    Function(String, String, String, String),
}

/// The name a drop asks to be typed before it goes through: a database's or
/// a collection's, whose data cannot be brought back.
fn typed_name(target: &RailTarget) -> Option<String> {
    match target {
        RailTarget::Database(_, database) => Some(database.clone()),
        RailTarget::Collection(_, _, collection) => Some(collection.clone()),
        _ => None,
    }
}

/// The confirmation of a drop that cannot be undone: Drop stays off until
/// the name is typed.
fn typed_confirm_card(
    title: &'static str,
    body: String,
    name: String,
    input: Entity<Input>,
    ready: bool,
    on_cancel: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    modal::card()
        .w(px(400.))
        .child(
            modal::card_body()
                .gap(px(10.))
                .child(modal::title(title))
                .child(modal::body(body))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .text_size(px(12.))
                        .text_color(content(0.6))
                        .child("Type")
                        .child(
                            div()
                                .font_family(crate::fonts::mono())
                                .text_color(content(0.95))
                                .child(name),
                        )
                        .child("to confirm."),
                )
                .child(
                    div()
                        .h(px(32.))
                        .px(px(10.))
                        .rounded_md()
                        .border_1()
                        .border_color(if ready {
                            Hsla::from(rgb(0xE06C75)).opacity(0.6)
                        } else {
                            content(0.12)
                        })
                        .bg(content(0.04))
                        .flex()
                        .items_center()
                        .child(input),
                )
                .child(
                    modal::actions()
                        .child(
                            modal::ghost_button("mongster-confirm-cancel", "Cancel")
                                .cursor_pointer()
                                .on_click(on_cancel),
                        )
                        .child(
                            modal::danger_button("mongster-confirm-action", "Drop")
                                .when(!ready, |button| button.opacity(0.4).cursor_not_allowed())
                                .when(ready, |button| button.cursor_pointer())
                                .on_click(on_confirm),
                        ),
                ),
        )
        .into_any_element()
}

/// The columns of a server's databases table.
#[derive(Clone, Copy, PartialEq)]
enum DatabaseColumn {
    Name,
    Storage,
    Collections,
    Indexes,
}

/// The server's own databases, which Mongster keeps in a System folder.
const SYSTEM_DATABASES: [&str; 2] = ["admin", "local"];

/// A database's collection, by profile id, database and name.
type CollectionKey = (String, String, String);

/// What the shell knows about a server it has opened.
#[derive(Clone)]
pub(crate) enum ServerState {
    Connecting,
    Ready(Vec<String>),
    Failed(String),
}

pub(crate) struct AppShell {
    store: Arc<Mutex<Store>>,
    profiles: Vec<ConnectionProfile>,
    /// The workspace's panes, left to right; there is always one.
    panes: Vec<Pane>,
    /// The pane the rail and Home open tabs in, by index.
    focused: usize,
    next_pane: u64,
    /// A title tab's right-click menu: where it opened, its pane and tab.
    tab_menu: Option<(Entity<Menu>, Point<Pixels>, u64, WorkspaceTab)>,
    _tab_menu_events: Option<Subscription>,
    dialog: Option<Entity<ConnectionDialog>>,
    dialog_events: Option<Subscription>,
    servers: HashMap<String, ServerState>,
    clients: HashMap<String, mongodb::Client>,
    /// The connections whose databases are on screen.
    open_connections: HashSet<String>,
    /// The databases whose collections are on screen.
    open_databases: HashSet<(String, String)>,
    /// The collections each database holds.
    collections: HashMap<(String, String), Vec<String>>,
    /// Whether the connections rail is folded away.
    rail_collapsed: bool,
    /// The connections rail's width, dragged from its right edge.
    rail_width: f32,
    /// The rail's tree takes the keyboard once clicked: typing jumps to a
    /// collection, as in Robo 3T.
    rail_focus: FocusHandle,
    rail_scroll: ScrollHandle,
    /// The collections the last paint of the rail showed, in order, each
    /// with its row's index in the list.
    rail_visible: RefCell<Vec<(CollectionKey, usize)>>,
    /// The collection the keyboard is on; Enter opens it.
    rail_cursor: Option<CollectionKey>,
    /// Scroll the list to the cursor on the next paint.
    rail_reveal: bool,
    /// What was typed for the jump, and when its last letter came.
    type_ahead: (String, Option<Instant>),
    /// The section of Settings on screen, while Settings is open.
    settings_section: Option<Section>,
    /// The documents view of each open collection tab, by its pane's id and
    /// the collection, so one collection open in two panes keeps two views.
    views: HashMap<(u64, String, String, String, u32), Entity<CollectionView>>,
    /// The rail's search field.
    search: Entity<Input>,
    _search_events: Subscription,
    /// The collections whose indexes are on screen, and the indexes read.
    open_collections: HashSet<CollectionKey>,
    indexes: HashMap<CollectionKey, Vec<Document>>,
    /// The databases whose functions are on screen, and the functions read.
    open_functions: HashSet<(String, String)>,
    functions: HashMap<(String, String), Vec<(String, String)>>,
    /// The rail's right-click menu: where it opened and what it acts on.
    rail_menu: Option<(Entity<Menu>, Point<Pixels>, RailTarget)>,
    _rail_menu_events: Option<Subscription>,
    /// The servers whose databases, and the databases whose collections,
    /// are being read right now: their rows show it.
    loading_servers: HashSet<String>,
    loading_databases: HashSet<(String, String)>,
    /// Each server's databases with their sizes, for its page's table.
    database_infos: HashMap<String, Vec<mongo::DatabaseInfo>>,
    /// The column the databases table sorts by, and whether it ascends.
    database_sort: (DatabaseColumn, bool),
    /// The master password's dialog, the connection waiting for it, and
    /// whether the vault was open when last looked at (to notice the idle
    /// lock).
    unlock: Option<(Entity<UnlockDialog>, Subscription)>,
    after_unlock: Option<ConnectionProfile>,
    vault_open: bool,
    /// Settings' Security page, made the first time it opens.
    security: Option<Entity<SecurityPanel>>,
    /// The update notice in the bottom-right corner, and Settings →
    /// About's update row.
    update_notice: Entity<crate::updater::UpdateNotice>,
    update_panel: Entity<crate::updater::UpdatePanel>,
    /// What Settings → Import found of each tool when it opened, and what
    /// the last import did.
    import_found: Vec<(import::Source, Option<import::Found>)>,
    import_note: Option<String>,
    /// The password a connection asks for, by profile id.
    password_prompt: Option<(Entity<PasswordDialog>, String)>,
    _password_events: Option<Subscription>,
    /// A connection waiting for its password prompt, opened on the next
    /// frame, where there is a window to focus it in.
    pending_password: Option<String>,
    /// Create Database, open for a server.
    database_dialog: Option<(Entity<DatabaseDialog>, String)>,
    _database_events: Option<Subscription>,
    /// The rail's view menu: what the connections tree shows.
    view_menu: Option<(Entity<Menu>, Point<Pixels>)>,
    _view_menu_events: Option<Subscription>,
    /// Settings' workspace theme select, open at the button's corner.
    theme_menu: Option<(Entity<Menu>, Point<Pixels>)>,
    _theme_menu_events: Option<Subscription>,
    /// The index or function being added or edited, with its server and
    /// database.
    object_dialog: Option<(Entity<ObjectDialog>, String, String)>,
    _object_events: Option<Subscription>,
    /// The index or function waiting for Drop or Remove to be confirmed.
    confirm: Option<RailTarget>,
    /// For a drop that cannot be undone, the field where its name is typed
    /// before Drop goes through.
    confirm_input: Option<Entity<Input>>,
    _confirm_input_events: Vec<Subscription>,
    /// The tree's folders a click opened or closed, by key.
    folders: HashMap<String, bool>,
    /// Each database's users, with their roles.
    users: HashMap<(String, String), Vec<(String, String)>>,
    /// The latest connection attempt of each server, so a slow answer to
    /// an older one is dropped.
    connecting: HashMap<String, u64>,
    attempts: u64,
    /// Connections whose "Connecting to…" or "could not connect" notice was
    /// closed; an attempt still running goes on. A new attempt shows it
    /// again.
    hidden_connecting: HashSet<String>,
    /// Why the last query picked in My Queries did not run.
    my_queries_note: Option<String>,
    /// My Queries' search, database, collection and order.
    queries_filters: super::my_queries::Filters,
    _queries_search_events: Subscription,
}

impl AppShell {
    pub(crate) fn new(store: Arc<Mutex<Store>>, cx: &mut Context<Self>) -> Self {
        let profiles = store
            .lock()
            .map(|store| profiles::load(&store))
            .unwrap_or_default();
        // Passwords from before the secret store move into it, and the file
        // is rewritten and wiped without them. Those the store cannot take
        // stay in memory for this session and are asked for next time.
        // Off the UI thread: the keyring may ask to be unlocked first.
        {
            let (migrating, snapshot) = (store.clone(), profiles.clone());
            let task = cx.background_executor().spawn(async move {
                migrating
                    .lock()
                    .map(|store| profiles::move_passwords_to_keyring(&store, &snapshot))
                    .unwrap_or_default()
            });
            cx.spawn(async move |this, cx| {
                let (moved, kept) = task.await;
                if moved + kept == 0 {
                    return;
                }
                let _ = this.update(cx, |_, cx| {
                    log::log(
                        cx,
                        if kept == 0 { Level::Info } else { Level::Error },
                        format!(
                            "Moved {moved} saved password(s) to the system's keychain; {kept} could not be moved and will be asked for."
                        ),
                    )
                });
            })
            .detach();
        }
        // Connections that outlived the last window come back with it.
        // Settings load once, and every window shares them.
        if !cx.has_global::<AppSettings>() {
            let settings = store
                .lock()
                .map(|store| AppSettings::load(&store))
                .unwrap_or_default();
            settings.apply_dates();
            cx.set_global(settings);
        }
        let rail_width = store
            .lock()
            .ok()
            .and_then(|store| store.setting(RAIL_WIDTH_KEY).ok().flatten())
            .and_then(|width| width.parse::<f32>().ok())
            .map_or(RAIL_WIDTH, |width| {
                width.clamp(RAIL_MIN_WIDTH, RAIL_MAX_WIDTH)
            });
        let live = cx.global::<LiveState>();
        let mut clients = HashMap::new();
        let mut servers = HashMap::new();
        for profile in &profiles {
            if let Some(client) = live.client(&profile.id) {
                clients.insert(profile.id.clone(), client);
                if let Some(databases) = live.databases(&profile.id) {
                    servers.insert(profile.id.clone(), ServerState::Ready(databases));
                }
            }
        }
        let search = cx.new(|cx| {
            Input::field(
                "Search connections",
                "Search connections",
                content(0.35),
                cx,
            )
        });
        let search_events = cx.subscribe(&search, |_, _, _: &Changed, cx| cx.notify());
        let queries_search = cx.new(|cx| Input::field("Search", "Search", content(0.35), cx));
        let queries_search_events =
            cx.subscribe(&queries_search, |_, _, _: &Changed, cx| cx.notify());
        let mut shell = Self {
            store,
            profiles,
            panes: vec![Pane {
                id: 0,
                tabs: vec![WorkspaceTab::Welcome],
                active: 0,
                size: 1.,
            }],
            focused: 0,
            next_pane: 1,
            tab_menu: None,
            _tab_menu_events: None,
            dialog: None,
            dialog_events: None,
            servers,
            clients,
            open_connections: HashSet::new(),
            open_databases: HashSet::new(),
            collections: HashMap::new(),
            views: HashMap::new(),
            settings_section: None,
            rail_collapsed: false,
            rail_width,
            rail_focus: cx.focus_handle(),
            rail_scroll: ScrollHandle::new(),
            rail_visible: RefCell::new(Vec::new()),
            rail_cursor: None,
            rail_reveal: false,
            type_ahead: (String::new(), None),
            search,
            _search_events: search_events,
            open_collections: HashSet::new(),
            indexes: HashMap::new(),
            open_functions: HashSet::new(),
            functions: HashMap::new(),
            rail_menu: None,
            _rail_menu_events: None,
            theme_menu: None,
            _theme_menu_events: None,
            view_menu: None,
            _view_menu_events: None,
            database_infos: HashMap::new(),
            loading_servers: HashSet::new(),
            loading_databases: HashSet::new(),
            database_sort: (DatabaseColumn::Name, true),
            database_dialog: None,
            _database_events: None,
            unlock: None,
            after_unlock: None,
            vault_open: vault::unlocked(),
            security: None,
            update_notice: cx.new(crate::updater::UpdateNotice::new),
            update_panel: cx.new(crate::updater::UpdatePanel::new),
            import_found: Vec::new(),
            import_note: None,
            password_prompt: None,
            _password_events: None,
            pending_password: None,
            object_dialog: None,
            _object_events: None,
            confirm: None,
            confirm_input: None,
            _confirm_input_events: Vec::new(),
            folders: HashMap::new(),
            users: HashMap::new(),
            connecting: HashMap::new(),
            attempts: 0,
            hidden_connecting: HashSet::new(),
            my_queries_note: None,
            queries_filters: super::my_queries::Filters {
                search: queries_search,
                database: None,
                collection: None,
                sort: Default::default(),
                ascending: true,
            },
            _queries_search_events: queries_search_events,
        };
        Self::watch_vault(cx);
        // A master password is asked for when the window opens.
        if vault::locked() {
            shell.open_unlock(None, cx);
        }
        shell
    }

    /// Opens the connection form for a new connection.
    pub(crate) fn open_new_connection(&mut self, cx: &mut Context<Self>) {
        self.open_dialog(None, cx);
    }

    /// Opens the connection form for a saved connection.
    pub(crate) fn edit_connection(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(profile) = self.profiles.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        self.open_dialog(Some(profile), cx);
    }

    fn open_dialog(&mut self, profile: Option<ConnectionProfile>, cx: &mut Context<Self>) {
        let dialog = match profile {
            Some(profile) => {
                let dialog = cx.new(|cx| ConnectionDialog::edit(&profile, cx));
                // Its saved password, read off the window's thread like a
                // connect does; a locked vault leaves the field empty.
                if profile.auth.save_password && profile.auth.needs_password() {
                    let id = profile.id.clone();
                    let task = cx
                        .background_executor()
                        .spawn(async move { secrets::load(&id) });
                    let weak = dialog.downgrade();
                    cx.spawn(async move |_, cx| {
                        if let Ok(Some(password)) = task.await {
                            let _ = weak
                                .update(cx, |dialog, cx| dialog.show_saved_password(password, cx));
                        }
                    })
                    .detach();
                }
                dialog
            }
            None => cx.new(ConnectionDialog::new),
        };
        self.dialog = Some(dialog.clone());
        self.dialog_events = Some(cx.subscribe(
            &dialog,
            |this, _, event: &ConnectionDialogEvent, cx| match event {
                ConnectionDialogEvent::Connect(profile) => {
                    this.close_dialog(cx);
                    this.save_profile(profile.clone(), cx);
                    this.open_tab(WorkspaceTab::Connection(profile.id.clone()), cx);
                    this.connect(profile.clone(), cx);
                }
                ConnectionDialogEvent::Save(profile) => {
                    this.close_dialog(cx);
                    this.save_profile(profile.clone(), cx);
                }
                ConnectionDialogEvent::Dismiss => this.close_dialog(cx),
            },
        ));
        cx.notify();
    }

    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        self.dialog_events = None;
        cx.notify();
    }

    /// Keeps a profile, replacing the one it edits (same id). A new profile
    /// is always added, even for a server and user the rail already lists.
    fn save_profile(&mut self, profile: ConnectionProfile, cx: &mut Context<Self>) {
        self.keep_profile(profile, cx).detach();
    }

    /// `save_profile`, with a task that tells whether the password was kept.
    fn keep_profile(
        &mut self,
        mut profile: ConnectionProfile,
        cx: &mut Context<Self>,
    ) -> gpui::Task<bool> {
        // A password left empty while editing keeps the one this session
        // already has; the saved one stays in the secret store untouched.
        if profile.auth.password.is_empty()
            && let Some(existing) = self.profiles.iter().find(|p| p.id == profile.id)
        {
            profile.auth.password = existing.auth.password.clone();
        }
        let kept = self.keep_password(&profile, cx);
        match self
            .profiles
            .iter()
            .position(|existing| existing.id == profile.id)
        {
            Some(index) => self.profiles[index] = profile,
            None => self.profiles.push(profile),
        }
        self.persist_profiles(cx);
        cx.notify();
        kept
    }

    /// Keeps a profile's password in the OS secret store, or takes it out
    /// when the profile no longer saves it. Off the UI thread: the store may
    /// answer over D-Bus or ask the user to unlock it.
    fn store_password(&mut self, profile: &ConnectionProfile, cx: &mut Context<Self>) {
        self.keep_password(profile, cx).detach();
    }

    /// `store_password`, with a task that tells whether it worked; failures
    /// are logged either way.
    fn keep_password(
        &mut self,
        profile: &ConnectionProfile,
        cx: &mut Context<Self>,
    ) -> gpui::Task<bool> {
        let id = profile.id.clone();
        let password = zeroize::Zeroizing::new(profile.auth.password.clone());
        let save = profile.auth.save_password;
        if save && password.is_empty() {
            return gpui::Task::ready(true);
        }
        let task = cx.background_executor().spawn(async move {
            if save {
                secrets::save(&id, &password)
            } else {
                secrets::delete(&id)
            }
        });
        cx.spawn(async move |this, cx| {
            let Err(error) = task.await else {
                return true;
            };
            let _ = this.update(cx, |_, cx| {
                log::log(
                    cx,
                    Level::Error,
                    format!("Cannot keep the password in the system's keychain: {error}"),
                )
            });
            false
        })
    }

    fn persist_profiles(&mut self, cx: &mut Context<Self>) {
        let result = match self.store.lock() {
            Ok(store) => profiles::save(&store, &self.profiles),
            Err(_) => Err("the store is unavailable".to_owned()),
        };
        if let Err(error) = result {
            log::log(
                cx,
                Level::Error,
                format!("Cannot save the connections: {error}"),
            );
        }
    }

    /// Connects straight to a connection string, without the form. A saved
    /// connection to the same server, user and authentication database is
    /// opened as it is; otherwise a new one is saved.
    pub(crate) fn connect_uri(&mut self, uri: String, cx: &mut Context<Self>) {
        let Ok(parsed) = super::profiles::parse_uri(&uri) else {
            return;
        };
        let address = parsed.without_credentials();
        if let Some(existing) = self.profiles.iter().find(|existing| {
            existing.uri == address
                && existing.auth.username == parsed.username
                && existing.auth.auth_source == parsed.auth_source
        }) {
            let mut profile = existing.clone();
            // The string's password serves this connect only.
            if !parsed.password.is_empty() {
                profile.auth.password = parsed.password.clone();
            }
            self.open_tab(WorkspaceTab::Connection(profile.id.clone()), cx);
            self.connect(profile, cx);
            return;
        }
        let profile = ConnectionProfile {
            id: super::profiles::new_id(),
            name: String::new(),
            uri: address,
            color: None,
            favorite: false,
            auth: super::profiles::Auth {
                username: parsed.username.clone(),
                password: parsed.password.clone(),
                auth_source: parsed.auth_source.clone(),
                mechanism: parsed.auth_mechanism.clone(),
                save_password: true,
            },
            tls: super::profiles::Tls {
                enabled: parsed.tls,
                allow_invalid_certificates: parsed.tls_allow_invalid_certificates,
                ca_file: parsed.tls_ca_file.clone(),
                cert_key_file: parsed.tls_cert_key_file.clone(),
            },
            general: super::profiles::General {
                read_preference: parsed.read_preference.clone(),
                replica_set: parsed.replica_set.clone(),
                direct_connection: parsed.direct_connection,
                app_name: parsed.app_name.clone(),
            },
            last_used: None,
        };
        self.save_profile(profile.clone(), cx);
        self.open_tab(WorkspaceTab::Connection(profile.id.clone()), cx);
        self.connect(profile, cx);
    }

    /// Opens a tab in the focused pane, or brings it forward there.
    fn open_tab(&mut self, tab: WorkspaceTab, cx: &mut Context<Self>) {
        let pane = &mut self.panes[self.focused];
        if let Some(index) = pane.tabs.iter().position(|open| *open == tab) {
            pane.active = index;
        } else {
            pane.tabs.push(tab);
            pane.active = pane.tabs.len() - 1;
        }
        cx.notify();
    }

    /// As in Robo 3T, a click on a collection's row selects it (the
    /// keyboard's place in the tree) and a double click opens a tab of it,
    /// another one when it is open already, as Open in New Tab does.
    fn click_collection(&mut self, tab: &WorkspaceTab, clicks: usize, cx: &mut Context<Self>) {
        if let WorkspaceTab::Collection(profile, database, collection, _) = tab {
            self.rail_cursor = Some((profile.clone(), database.clone(), collection.clone()));
            if clicks == 2 {
                self.open_collection_copy(
                    profile.clone(),
                    database.clone(),
                    collection.clone(),
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Opens one more tab of a collection in the focused pane, with its
    /// own query and page, numbered after the copies already open.
    fn open_collection_copy(
        &mut self,
        profile: String,
        database: String,
        collection: String,
        cx: &mut Context<Self>,
    ) {
        let copy = self.next_copy(&profile, &database, &collection);
        self.open_tab(
            WorkspaceTab::Collection(profile, database, collection, copy),
            cx,
        );
    }

    /// The number a new tab of a collection takes: after the copies open.
    fn next_copy(&self, profile: &str, database: &str, collection: &str) -> u32 {
        self.panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .filter_map(|tab| match tab {
                WorkspaceTab::Collection(p, d, c, n)
                    if p == profile && d == database && c == collection =>
                {
                    Some(n + 1)
                }
                _ => None,
            })
            .max()
            .unwrap_or(0)
    }

    /// A collection tab whose query ran on another collection becomes that
    /// collection's tab, numbered after the copies of it open, in the same
    /// place. Its view goes along, so the query and results stay.
    fn retarget_tab(
        &mut self,
        view: &Entity<CollectionView>,
        collection: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self
            .views
            .iter()
            .find(|(_, open)| *open == view)
            .map(|(key, _)| key.clone())
        else {
            return;
        };
        let (pane_id, profile, database, old, copy) = key.clone();
        let Some(pane) = self.pane_index(pane_id) else {
            return;
        };
        let old_tab = WorkspaceTab::Collection(profile.clone(), database.clone(), old, copy);
        let Some(position) = self.panes[pane].tabs.iter().position(|tab| *tab == old_tab) else {
            return;
        };
        let next = self.next_copy(&profile, &database, collection);
        let Some(view) = self.views.remove(&key) else {
            return;
        };
        self.views.insert(
            (
                pane_id,
                profile.clone(),
                database.clone(),
                collection.to_owned(),
                next,
            ),
            view,
        );
        self.panes[pane].tabs[position] =
            WorkspaceTab::Collection(profile, database, collection.to_owned(), next);
        cx.notify();
    }

    fn close_tab(&mut self, pane: usize, index: usize, cx: &mut Context<Self>) {
        let Some(open) = self.panes.get_mut(pane) else {
            return;
        };
        if index >= open.tabs.len() {
            return;
        }
        open.tabs.remove(index);
        // A tab closed before the open one shifts it left; keep it open.
        if index < open.active {
            open.active -= 1;
        }
        self.prune_panes();
        cx.notify();
    }

    fn pane_index(&self, id: u64) -> Option<usize> {
        self.panes.iter().position(|pane| pane.id == id)
    }

    /// Tidies up after tabs leave: a pane left without a tab of its own
    /// closes and gives its width to its neighbour, the last pane falls back
    /// to Welcome, and the views whose tab is gone go with it.
    fn prune_panes(&mut self) {
        let focused = self.panes.get(self.focused).map(|pane| pane.id);
        let mut index = 0;
        while index < self.panes.len() {
            if self.panes.len() > 1 && self.panes[index].shown_tabs() == 0 {
                let gone = self.panes.remove(index);
                self.panes[index.saturating_sub(1)].size += gone.size;
            } else {
                index += 1;
            }
        }
        for pane in &mut self.panes {
            if pane.tabs.is_empty() {
                pane.tabs.push(WorkspaceTab::Welcome);
            }
            pane.active = pane.active.min(pane.tabs.len() - 1);
        }
        // The focused pane stays focused; if it closed, its neighbour is.
        self.focused = focused
            .and_then(|id| self.pane_index(id))
            .unwrap_or(self.focused.saturating_sub(1))
            .min(self.panes.len() - 1);
        let panes = &self.panes;
        self.views
            .retain(|(pane, profile, database, collection, copy), _| {
                panes.iter().any(|open| {
                    open.id == *pane
                        && open.tabs.iter().any(|tab| {
                            matches!(tab, WorkspaceTab::Collection(p, d, c, n)
                            if p == profile && d == database && c == collection && n == copy)
                        })
                })
            });
    }

    /// Moves a tab to another pane, or elsewhere in its own strip: before
    /// the tab at `index`, or at the end. A collection takes its view along,
    /// so its query and page stay; where the collection is open already,
    /// that tab comes forward instead.
    fn move_tab(
        &mut self,
        from: u64,
        tab: &WorkspaceTab,
        to: u64,
        index: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let (Some(source), Some(target)) = (self.pane_index(from), self.pane_index(to)) else {
            return;
        };
        let Some(position) = self.panes[source].tabs.iter().position(|open| open == tab) else {
            return;
        };
        let moved = self.panes[source].tabs.remove(position);
        if position < self.panes[source].active {
            self.panes[source].active -= 1;
        }
        if source == target {
            let pane = &mut self.panes[target];
            let at = index.unwrap_or(pane.tabs.len()).min(pane.tabs.len());
            pane.tabs.insert(at, moved);
            pane.active = at;
        } else {
            let view = match &moved {
                WorkspaceTab::Collection(p, d, c, n) => {
                    self.views
                        .remove(&(from, p.clone(), d.clone(), c.clone(), *n))
                }
                _ => None,
            };
            let pane = &mut self.panes[target];
            if let Some(open) = pane.tabs.iter().position(|open| *open == moved) {
                pane.active = open;
            } else {
                let at = index.unwrap_or(pane.tabs.len()).min(pane.tabs.len());
                if let (Some(view), WorkspaceTab::Collection(p, d, c, n)) = (view, &moved) {
                    self.views
                        .insert((to, p.clone(), d.clone(), c.clone(), *n), view);
                }
                pane.tabs.insert(at, moved);
                pane.active = at;
            }
        }
        self.focused = target;
        self.prune_panes();
        cx.notify();
    }

    /// Opens a new pane beside `beside`, after it or before it, and moves
    /// the tab into it. The new pane takes half of the one it splits.
    fn split_tab(
        &mut self,
        from: u64,
        tab: &WorkspaceTab,
        beside: u64,
        after: bool,
        cx: &mut Context<Self>,
    ) {
        let (Some(source), Some(target)) = (self.pane_index(from), self.pane_index(beside)) else {
            return;
        };
        if !self.panes[source].tabs.contains(tab) {
            return;
        }
        // A pane's only tab split off it would leave things as they were.
        if source == target && self.panes[source].shown_tabs() < 2 {
            return;
        }
        let size = self.panes[target].size / 2.;
        self.panes[target].size = size;
        let id = self.next_pane;
        self.next_pane += 1;
        let at = if after { target + 1 } else { target };
        self.panes.insert(
            at,
            Pane {
                id,
                tabs: Vec::new(),
                active: 0,
                size,
            },
        );
        self.move_tab(from, tab, id, None, cx);
    }

    /// Moves the divider after pane `index` to `x`, keeping the panes on
    /// both sides at least MIN_PANE_WIDTH wide.
    fn resize_panes(
        &mut self,
        index: usize,
        x: Pixels,
        bounds: gpui::Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let width = bounds.size.width.as_f32();
        if index + 1 >= self.panes.len() || width <= 0. {
            return;
        }
        let total: f32 = self.panes.iter().map(|pane| pane.size).sum();
        let start: f32 = self.panes[..index].iter().map(|pane| pane.size).sum();
        let pair = self.panes[index].size + self.panes[index + 1].size;
        let min = (MIN_PANE_WIDTH / width * total).min(pair / 2.);
        let left = ((x - bounds.left()).as_f32() / width * total - start).clamp(min, pair - min);
        self.panes[index].size = left;
        self.panes[index + 1].size = pair - left;
        cx.notify();
    }

    /// A title tab's right-click menu: split it off, move it to the pane
    /// beside, or close it.
    fn open_tab_menu(
        &mut self,
        pane: u64,
        tab: WorkspaceTab,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.pane_index(pane) else {
            return;
        };
        let mut items: Vec<MenuItem> = Vec::new();
        if matches!(tab, WorkspaceTab::Collection(..)) {
            items.push(
                MenuAction::new("duplicate", "Duplicate Tab")
                    .icon("plus")
                    .into(),
            );
        }
        items.extend([MenuAction::new("split-right", "Split Right")
            .icon("split-right")
            .disabled(self.panes[index].shown_tabs() < 2)
            .into()]);
        if index > 0 {
            items.push(
                MenuAction::new("move-left", "Move to Left Pane")
                    .icon("chevron-left")
                    .into(),
            );
        }
        if index + 1 < self.panes.len() {
            items.push(
                MenuAction::new("move-right", "Move to Right Pane")
                    .icon("chevron-right")
                    .into(),
            );
        }
        items.push(MenuItem::Separator);
        // What each close would leave: the tabs before and after this one
        // that the strip shows (Welcome is the home page, never closed).
        let tabs = &self.panes[index].tabs;
        let at = tabs.iter().position(|open| *open == tab).unwrap_or(0);
        let shown = |tab: &WorkspaceTab| *tab != WorkspaceTab::Welcome;
        let before = tabs[..at].iter().filter(|tab| shown(tab)).count();
        let after = tabs[at + 1..].iter().filter(|tab| shown(tab)).count();
        items.extend([
            MenuAction::new("close-tab", "Close Tab")
                .icon("close")
                .into(),
            MenuAction::new("close-others", "Close Other Tabs")
                .disabled(before + after == 0)
                .into(),
            MenuAction::new("close-left", "Close Tabs to the Left")
                .disabled(before == 0)
                .into(),
            MenuAction::new("close-right", "Close Tabs to the Right")
                .disabled(after == 0)
                .into(),
            MenuItem::Separator,
            MenuAction::new("close-all", "Close All Tabs").into(),
        ]);
        let menu = cx.new(|cx| Menu::new("Mongster", items, window, cx));
        self._tab_menu_events =
            Some(
                cx.subscribe_in(&menu, window, |this, _, event: &MenuEvent, _, cx| {
                    let Some((_, _, pane, tab)) = this.tab_menu.take() else {
                        return;
                    };
                    this._tab_menu_events = None;
                    if let MenuEvent::Picked(id, _) = event {
                        this.run_tab_menu(id, pane, tab, cx);
                    }
                    cx.notify();
                }),
            );
        self.tab_menu = Some((menu, position, pane, tab));
        cx.notify();
    }

    fn run_tab_menu(&mut self, id: &str, pane: u64, tab: WorkspaceTab, cx: &mut Context<Self>) {
        let Some(index) = self.pane_index(pane) else {
            return;
        };
        match id {
            "duplicate" => {
                if let WorkspaceTab::Collection(profile, database, collection, _) = tab {
                    self.focused = index;
                    self.open_collection_copy(profile, database, collection, cx);
                }
            }
            "split-right" => self.split_tab(pane, &tab, pane, true, cx),
            "move-left" if index > 0 => {
                let to = self.panes[index - 1].id;
                self.move_tab(pane, &tab, to, None, cx);
            }
            "move-right" if index + 1 < self.panes.len() => {
                let to = self.panes[index + 1].id;
                self.move_tab(pane, &tab, to, None, cx);
            }
            "close-tab" => {
                if let Some(at) = self.panes[index].tabs.iter().position(|open| *open == tab) {
                    self.close_tab(index, at, cx);
                }
            }
            "close-others" => self.close_tabs(index, &tab, |i, at| i == at, cx),
            "close-left" => self.close_tabs(index, &tab, |i, at| i >= at, cx),
            "close-right" => self.close_tabs(index, &tab, |i, at| i <= at, cx),
            "close-all" => self.close_tabs(index, &tab, |_, _| false, cx),
            _ => {}
        }
    }

    /// Closes a pane's tabs around `tab`: `keep` decides by each tab's
    /// place and `tab`'s. Welcome stays; `tab` stays open on screen when it
    /// is kept.
    fn close_tabs(
        &mut self,
        index: usize,
        tab: &WorkspaceTab,
        keep: impl Fn(usize, usize) -> bool,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.panes.get_mut(index) else {
            return;
        };
        let Some(at) = pane.tabs.iter().position(|open| open == tab) else {
            return;
        };
        let mut place = 0;
        pane.tabs.retain(|open| {
            let kept = *open == WorkspaceTab::Welcome || keep(place, at);
            place += 1;
            kept
        });
        pane.active = pane
            .tabs
            .iter()
            .position(|open| open == tab)
            .unwrap_or(pane.tabs.len().saturating_sub(1));
        self.prune_panes();
        cx.notify();
    }

    /// Asks for the master password; `then` connects once it is typed.
    fn open_unlock(&mut self, then: Option<ConnectionProfile>, cx: &mut Context<Self>) {
        if then.is_some() {
            self.after_unlock = then;
        }
        if self.unlock.is_some() {
            return;
        }
        let dialog = cx.new(UnlockDialog::new);
        let events = cx.subscribe(&dialog, |this, _, event: &UnlockEvent, cx| {
            this.unlock = None;
            let pending = this.after_unlock.take();
            match event {
                UnlockEvent::Unlocked => {
                    this.vault_open = true;
                    if let Some(profile) = pending {
                        this.connect(profile, cx);
                    }
                }
                UnlockEvent::Reset => {
                    log::log(
                        cx,
                        Level::Info,
                        "Removed the forgotten master password and the passwords it sealed."
                            .to_owned(),
                    );
                    if let Some(profile) = pending {
                        this.connect(profile, cx);
                    }
                }
                UnlockEvent::Dismiss => {}
            }
            cx.notify();
        });
        self.unlock = Some((dialog, events));
        cx.notify();
    }

    /// Watches the idle lock: every few seconds, locks if Mongster sat
    /// unused too long, and asks for the master password once it did.
    fn watch_vault(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(10))
                    .await;
                vault::lock_if_idle();
                let alive = this.update(cx, |this, cx| {
                    if vault::unlocked() {
                        this.vault_open = true;
                        // Unlocked in another window: this one's dialog goes.
                        if this.unlock.take().is_some() {
                            if let Some(profile) = this.after_unlock.take() {
                                this.connect(profile, cx);
                            }
                            cx.notify();
                        }
                    } else if this.vault_open && vault::enabled() {
                        this.vault_open = false;
                        this.open_unlock(None, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Opens a server and reads the databases it holds.
    fn connect(&mut self, profile: ConnectionProfile, cx: &mut Context<Self>) {
        // A saved password sealed by the master password waits for it.
        if profile.auth.password.is_empty()
            && profile.auth.needs_password()
            && profile.auth.save_password
            && vault::locked()
        {
            self.open_unlock(Some(profile), cx);
            return;
        }
        let id = profile.id.clone();
        self.servers.insert(id.clone(), ServerState::Connecting);
        self.hidden_connecting.remove(&id);
        self.attempts += 1;
        let attempt = self.attempts;
        self.connecting.insert(id.clone(), attempt);
        self.open_connections.insert(id.clone());
        let uri = profile.connection_string();
        // The password: this session's, else the secret store's. A login
        // without either asks for it instead of failing to authenticate.
        let session = (!profile.auth.password.is_empty())
            .then(|| zeroize::Zeroizing::new(profile.auth.password.clone()));
        let needs_password = profile.auth.needs_password();
        let from_store = needs_password && profile.auth.save_password;
        let store_id = id.clone();
        let task = cx.background_executor().spawn(async move {
            let password = session.or_else(|| {
                from_store
                    .then(|| secrets::load(&store_id).ok().flatten())
                    .flatten()
            });
            if needs_password && password.is_none() {
                return Err(None);
            }
            mongo::connect(&uri, password).map_err(Some)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                // Disconnected, removed or reconnected meanwhile: this
                // answer is stale.
                _ if !matches!(this.servers.get(&id), Some(ServerState::Connecting))
                    || this.connecting.get(&id) != Some(&attempt) => {}
                Ok((client, databases)) => {
                    this.clients.insert(id.clone(), client.clone());
                    this.servers
                        .insert(id.clone(), ServerState::Ready(databases.clone()));
                    // Kept app-wide, so a new window finds the server open.
                    cx.global::<LiveState>().connect(&id, client, databases);
                    this.load_database_overview(&id, cx);
                    cx.notify();
                }
                Err(None) => {
                    this.servers.remove(&id);
                    this.connecting.remove(&id);
                    this.ask_password(&id, cx);
                }
                Err(Some(error)) => {
                    // The window shows one sentence; the log keeps the
                    // driver's full error.
                    log::log(cx, Level::Error, format!("connect: {}", error.detail));
                    this.servers
                        .insert(id.clone(), ServerState::Failed(error.summary));
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks for a connection's password, then connects with it.
    fn ask_password(&mut self, id: &str, cx: &mut Context<Self>) {
        self.pending_password = Some(id.to_owned());
        cx.notify();
    }

    fn open_password_prompt(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.profiles.iter().find(|p| p.id == id) else {
            return;
        };
        let (label, username) = (profile.label(), profile.auth.username.clone());
        let dialog = cx.new(|cx| PasswordDialog::new(label, username, window, cx));
        self._password_events = Some(cx.subscribe(&dialog, |this, _, event, cx| {
            let Some((_, id)) = this.password_prompt.take() else {
                return;
            };
            this._password_events = None;
            if let PasswordEvent::Connect { password, save } = event
                && let Some(profile) = this.profiles.iter_mut().find(|p| p.id == id)
            {
                // Kept for this session; saved only when asked to.
                profile.auth.password = password.to_string();
                if *save {
                    profile.auth.save_password = true;
                }
                let profile = profile.clone();
                if *save {
                    this.store_password(&profile, cx);
                    this.persist_profiles(cx);
                }
                this.connect(profile, cx);
            }
            cx.notify();
        }));
        self.password_prompt = Some((dialog, id));
        cx.notify();
    }

    /// Opens a database's collections.
    fn open_database(&mut self, profile: &str, database: &str, cx: &mut Context<Self>) {
        let key = (profile.to_owned(), database.to_owned());
        if self.open_databases.contains(&key) {
            self.open_databases.remove(&key);
            cx.notify();
            return;
        }
        self.open_databases.insert(key);
        self.refresh_collections(profile, database, cx);
        cx.notify();
    }

    /// The tab's title.
    fn tab_title(&self, tab: &WorkspaceTab) -> String {
        match tab {
            WorkspaceTab::Welcome => "Welcome".to_owned(),
            WorkspaceTab::Connection(id) => self
                .profiles
                .iter()
                .find(|profile| &profile.id == id)
                .map(|profile| profile.label())
                .unwrap_or_else(|| "Connection".to_owned()),
            // Extra tabs of a collection are numbered: products (2).
            WorkspaceTab::Collection(_, _, collection, 0) => collection.clone(),
            WorkspaceTab::Collection(_, _, collection, copy) => {
                format!("{collection} ({})", copy + 1)
            }
            WorkspaceTab::MyQueries => "My Queries".to_owned(),
        }
    }

    /// What a tab's tooltip shows: its title in full, and for a collection
    /// where it lives (`shop.orders — Local development`).
    fn tab_tooltip(&self, tab: &WorkspaceTab) -> String {
        match tab {
            WorkspaceTab::Collection(profile, database, ..) => {
                let title = self.tab_title(tab);
                match self.profiles.iter().find(|p| &p.id == profile) {
                    Some(p) => format!("{database}.{title} — {}", p.label()),
                    None => format!("{database}.{title}"),
                }
            }
            _ => self.tab_title(tab),
        }
    }

    /// The tab's glyph.
    fn tab_icon(&self, tab: &WorkspaceTab) -> &'static str {
        match tab {
            WorkspaceTab::Welcome => "dashboard",
            WorkspaceTab::Connection(_) => "package",
            WorkspaceTab::Collection(..) => "db-collection",
            WorkspaceTab::MyQueries => "braces",
        }
    }

    /// The strip of tabs above the page, as in Compass: flat tabs split by
    /// hairlines, the open one lifted onto the page's surface with an
    /// accent line along its top, and a plus at the end for a new connection.
    ///
    /// Each pane has its own. A tab dragged onto another tab lands before
    /// it, onto the strip's empty end at the end, both in other panes too.
    fn title_tabs(&mut self, pane: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let tabs = self.panes[pane].tabs.clone();
        let active = self.panes[pane].active;
        let pane_id = self.panes[pane].id;
        let first = pane == 0;
        let last = pane + 1 == self.panes.len();
        // With panes side by side, the open tab of a pane out of focus is
        // a shade quieter.
        let focused = pane == self.focused || self.panes.len() == 1;
        let tab_elements: Vec<_> = tabs
            .into_iter()
            .enumerate()
            .filter(|(_, tab)| *tab != WorkspaceTab::Welcome)
            .map(|(index, tab)| {
                let selected = index == active;
                let title = self.tab_title(&tab);
                let tooltip = self.tab_tooltip(&tab);
                let glyph = self.tab_icon(&tab);
                // The title tab: the icon and the title, with the close
                // button over its end.
                let dragged = DraggedTab {
                    pane: pane_id,
                    tab: tab.clone(),
                    title: title.clone(),
                    glyph,
                };
                let menu_tab = tab.clone();
                div()
                    .id(format!("mongster-tab-{index}"))
                    .group("mongster-tab")
                    .role(Role::Tab)
                    .aria_label(title.clone())
                    .aria_selected(selected)
                    .tooltip(label_tooltip(tooltip))
                    .cursor_pointer()
                    .w(px(TAB_WIDTH))
                    .h(px(TOP_BAR_HEIGHT))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .relative()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.panes[pane].active = index;
                            this.focused = pane;
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.open_tab_menu(
                                pane_id,
                                menu_tab.clone(),
                                event.position,
                                window,
                                cx,
                            )
                        }),
                    )
                    .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                        this.move_tab(dragged.pane, &dragged.tab, pane_id, Some(index), cx)
                    }))
                    .child(
                        title_tab_plate(selected, false)
                            .text_color(content(match (selected, focused) {
                                (true, true) => 1.,
                                (true, false) => 0.75,
                                _ => 0.5,
                            }))
                            .w_full()
                            .min_w_0()
                            .pl(px(10.))
                            .pr_7()
                            .gap(px(8.))
                            .group_hover("mongster-tab", |s| {
                                s.text_color(content(1.)).bg(title_tab_fill(selected, true))
                            })
                            .child(icon(glyph, 14.).flex_shrink_0())
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(TITLE_TAB_TEXT_SIZE))
                                    .child(title.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id(format!("mongster-tab-close-{index}"))
                            .role(Role::Button)
                            .aria_label(format!("Close {title}"))
                            .absolute()
                            .right_1()
                            .top(px((TOP_BAR_HEIGHT - 20.) / 2.))
                            .size(px(20.))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.)
                            .group_hover("mongster-tab", |s| s.opacity(1.))
                            .hover(|s| s.bg(content(0.1)))
                            .child(icon("close", 12.))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.close_tab(pane, index, cx)
                                }),
                            ),
                    )
            })
            .collect();
        div()
            .h(px(TOP_BAR_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .bg(shell_fill())
            .border_b_1()
            .border_color(content(0.07))
            .drag_over::<DraggedTab>(|strip, _, _, _| strip.bg(title_tab_fill(false, true)))
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                this.move_tab(dragged.pane, &dragged.tab, pane_id, None, cx)
            }))
            // With the rail folded away, its toggle heads the first strip.
            .when(first && self.rail_collapsed, |strip| {
                strip
                    .pl(px(crate::chrome::leading_controls_width(window).max(8.)))
                    .child(self.rail_toggle(cx))
                    .child(self.home_button(cx))
            })
            // Welcome is the home page, opened from the rail's Home button,
            // not a tab of its own. A narrow pane scrolls its tabs.
            .when(!tab_elements.is_empty(), |strip| {
                strip.child(
                    div()
                        .id("mongster-tabs")
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .overflow_x_scroll()
                        .children(tab_elements),
                )
            })
            // The empty end of the strip moves the window, and leaves room
            // for the caption buttons the app draws on Wayland.
            .child(crate::chrome::titlebar_drag_area().flex_1())
            .when(last, |strip| {
                strip.child(
                    div()
                        .w(px(crate::chrome::client_controls_width(window)))
                        .flex_shrink_0(),
                )
            })
            .into_any_element()
    }

    /// The left rail, laid out like Compass's: the app's name, the
    /// connections header with its actions, a search field and the tree of
    /// connections, databases and collections.
    fn rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let query = self
            .search
            .read(cx)
            .content
            .to_string()
            .trim()
            .to_lowercase();
        let selected = self.panes[self.focused].active_tab().cloned();
        let mut rows: Vec<AnyElement> = Vec::new();
        self.rail_visible.borrow_mut().clear();
        // As in Robo 3T, the rail holds only the connections opened in this
        // session (connecting, connected or failed); the saved ones wait on
        // the welcome page. Favourites are pinned at the top; the rest keep
        // their order.
        let mut profiles: Vec<_> = self
            .profiles
            .iter()
            .filter(|profile| self.servers.contains_key(&profile.id))
            .cloned()
            .collect();
        let count = profiles.len();
        profiles.sort_by_key(|profile| !profile.favorite);
        for profile in profiles {
            self.push_connection_rows(&profile, &query, selected.as_ref(), &mut rows, cx);
        }
        if std::mem::take(&mut self.rail_reveal)
            && let Some(row) = self
                .rail_visible
                .borrow()
                .iter()
                .find(|(key, _)| Some(key) == self.rail_cursor.as_ref())
                .map(|(_, row)| *row)
        {
            self.rail_scroll.scroll_to_item(row);
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(content(0.4))
                    .child(if query.is_empty() {
                        "No open connections."
                    } else {
                        "Nothing matches the search."
                    })
                    .when(query.is_empty(), |d| {
                        d.child(
                            div()
                                .id("mongster-rail-open-connection")
                                .text_color(accent_color())
                                .cursor_pointer()
                                .hover(|s| s.underline())
                                .child("Open a connection…")
                                .on_click(cx.listener(|this, _, _, cx| this.go_home(cx))),
                        )
                    })
                    .into_any_element(),
            );
        }
        div()
            .relative()
            .w(px(self.rail_width))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(shell_fill())
            .border_r_1()
            .border_color(content(0.07))
            .child(
                // The right edge's grip: drags to make the rail wider or
                // narrower.
                div()
                    .id("mongster-rail-edge")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-4.))
                    .w(px(7.))
                    .cursor_col_resize()
                    .on_drag(DraggedRailEdge, |edge, _, _, cx| cx.new(|_| edge.clone())),
            )
            .child(
                // The rail's header: its buttons, flush right; the space
                // before them moves the window and maximizes it on a double
                // click, like the rest of the title bar.
                div()
                    .h(px(TOP_BAR_HEIGHT))
                    .flex_shrink_0()
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(crate::chrome::titlebar_drag_area().flex_1())
                    .child(self.rail_toggle(cx))
                    .child(self.home_button(cx))
                    .child(
                        icon_button("mongster-settings", "Settings", "settings").on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.open_settings(Section::Appearance, cx)
                            }),
                        ),
                    ),
            )
            .child(self.rail_navigation(cx))
            .child(
                // The connections header: small caps, the count and actions.
                div()
                    .h(px(30.))
                    .flex_shrink_0()
                    .pl(px(14.))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.5))
                            .child("CONNECTIONS")
                            .child(div().text_color(content(0.3)).child(format!("({count})"))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(
                                icon_button("mongster-rail-connect", "Open a connection", "plus")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| this.go_home(cx)),
                                    ),
                            )
                            .child(
                                icon_button("mongster-view-menu", "Show in sidebar", "sliders")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                            this.open_view_menu(event.position, window, cx)
                                        }),
                                    ),
                            )
                            .child(
                                icon_button(
                                    "mongster-collapse-all",
                                    "Collapse all",
                                    "fold-vertical",
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| this.collapse_all(cx)),
                                ),
                            ),
                    ),
            )
            .child(
                // The search field, in the shared field treatment.
                div().flex_shrink_0().px(px(10.)).pb(px(8.)).child(
                    div()
                        .h(px(30.))
                        .rounded_md()
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.04))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(icon("search", 13.).text_color(content(0.35)))
                        .child(div().flex_1().min_w_0().child(self.search.clone())),
                ),
            )
            .child(
                div()
                    .id("mongster-connections-list")
                    .track_focus(&self.rail_focus)
                    .key_context("MongsterRail")
                    .on_key_down(cx.listener(Self::rail_key_down))
                    // A click in the tree gives it the keyboard.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| window.focus(&this.rail_focus, cx)),
                    )
                    .track_scroll(&self.rail_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(6.))
                    .pb(px(8.))
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .into_any_element()
    }

    /// One connection's rows in the rail: the server, then its databases and
    /// their collections when they are open. With a search, only what
    /// matches is kept, and the databases holding a match open by themselves.
    fn push_connection_rows(
        &self,
        profile: &ConnectionProfile,
        query: &str,
        selected: Option<&WorkspaceTab>,
        rows: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let id = profile.id.clone();
        let matches = |text: &str| query.is_empty() || text.to_lowercase().contains(query);
        let databases = match self.servers.get(&id) {
            Some(ServerState::Ready(databases)) => databases.clone(),
            _ => Vec::new(),
        };
        let server_matches = matches(&profile.label()) || matches(&profile.address());
        // The databases to show, each with the collections to show under it.
        let mut shown: Vec<(String, Vec<String>, bool)> = Vec::new();
        for database in &databases {
            let key = (id.clone(), database.clone());
            let collections = self.collections.get(&key).cloned().unwrap_or_default();
            let database_matches = server_matches || matches(database);
            let kept: Vec<String> = collections
                .into_iter()
                .filter(|collection| database_matches || matches(collection))
                .collect();
            if !database_matches && kept.is_empty() {
                continue;
            }
            let open =
                self.open_databases.contains(&key) || (!query.is_empty() && !kept.is_empty());
            shown.push((database.clone(), kept, open));
        }
        if !server_matches && shown.is_empty() {
            return;
        }
        let expanded = self.open_connections.contains(&id) || !query.is_empty();
        let state = self.servers.get(&id).cloned();
        let not_open = state.is_none() || matches!(state, Some(ServerState::Failed(_)));
        let connected = matches!(state, Some(ServerState::Ready(_)));
        let is_selected = matches!(selected, Some(WorkspaceTab::Connection(tab)) if *tab == id);

        let open_id = id.clone();
        let edit_id = id.clone();
        let menu_id = id.clone();
        rows.push(
            tree_row(
                format!("mongster-connection-{id}"),
                0,
                Some(expanded),
                is_selected,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.open_tab(WorkspaceTab::Connection(open_id.clone()), cx);
                    this.toggle_connection(&open_id, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_rail_menu(
                        RailTarget::Connection(menu_id.clone()),
                        event.position,
                        window,
                        cx,
                    );
                }),
            )
            .child(
                // Compass's server glyph: a rack, or a monitor with a dot
                // in its corner once the server is open. One ink, no colour.
                div()
                    .relative()
                    .size(px(16.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        icon(
                            if connected {
                                "db-server-open"
                            } else {
                                "db-server"
                            },
                            16.,
                        )
                        .text_color(tree_ink(is_selected)),
                    )
                    .when(connected, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(-1.))
                                .bottom(px(-1.))
                                .size(px(6.))
                                .rounded_full()
                                .border_1()
                                .border_color(shell_fill())
                                .bg(content(0.85)),
                        )
                    })
                    .when(matches!(state, Some(ServerState::Failed(_))), |d| {
                        d.child(
                            icon("alert-triangle", 10.)
                                .absolute()
                                .right(px(-3.))
                                .bottom(px(-3.))
                                .text_color(rgb(0xE06C75)),
                        )
                    }),
            )
            .child(row_label(profile.label(), 0.88, is_selected))
            .when(connected, |row| {
                let reload = id.clone();
                row.child(load_button(
                    format!("mongster-load-databases-{id}"),
                    "Load databases",
                    self.loading_servers.contains(&id),
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.load_database_overview(&reload, cx);
                    }),
                ))
            })
            // One control at the row's end: the Connect badge while the
            // server is not open (its arrow opens the connection's menu),
            // else the … button with that same menu.
            .when(not_open, |row| row.child(self.connect_button(&id, cx)))
            .when(!not_open, |row| {
                row.child({
                    // The connection's menu, the same as a right click.
                    let menu_open = matches!(
                        &self.rail_menu,
                        Some((_, _, RailTarget::Connection(open))) if *open == id
                    );
                    div()
                        .id(format!("mongster-connection-menu-{id}"))
                        .cursor_pointer()
                        .size(px(20.))
                        .flex_shrink_0()
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(!menu_open, |d| {
                            d.opacity(0.)
                                .group_hover("mongster-tree-row", |s| s.opacity(1.))
                        })
                        .when(menu_open, |d| d.bg(content(0.12)))
                        .hover(|s| s.bg(content(0.12)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.open_rail_menu(
                                    RailTarget::Connection(edit_id.clone()),
                                    event.position,
                                    window,
                                    cx,
                                );
                            }),
                        )
                        .child(icon("more-horizontal", 14.).text_color(tree_ink(false)))
                })
            })
            .into_any_element(),
        );
        if !expanded {
            return;
        }
        // A server that could not be opened shows nothing under it: its
        // glyph carries a warning, and a notice at the bottom left says why.
        if matches!(state, Some(ServerState::Failed(_))) {
            return;
        }
        // Mongster keeps the server's own databases, admin and local, in a
        // System folder above the rest.
        let (system, user): (Vec<_>, Vec<_>) = shown
            .into_iter()
            .partition(|(database, _, _)| SYSTEM_DATABASES.contains(&database.as_str()));
        if !system.is_empty() && cx.global::<AppSettings>().sidebar.system_databases {
            let folder = format!("system-dbs:{id}");
            let open = self.folder_open(&folder, false) || !query.is_empty();
            rows.push(self.folder_row(folder, 1, open, "System".to_owned(), None, cx));
            if open {
                for (database, collections, db_open) in system {
                    self.push_database_rows(
                        &id,
                        database,
                        collections,
                        db_open,
                        2,
                        selected,
                        rows,
                        cx,
                    );
                }
            }
        }
        for (database, collections, db_open) in user {
            self.push_database_rows(&id, database, collections, db_open, 1, selected, rows, cx);
        }
    }

    /// Whether a folder of the tree is open, `default` until it is clicked.
    fn folder_open(&self, key: &str, default: bool) -> bool {
        self.folders.get(key).copied().unwrap_or(default)
    }

    fn toggle_folder(&mut self, key: String, default: bool, cx: &mut Context<Self>) {
        let open = self.folder_open(&key, default);
        self.folders.insert(key, !open);
        cx.notify();
    }

    /// A folder of the tree, as Mongster groups it: System, Collections,
    /// Indexes, Users. Every folder in it starts closed but Collections and
    /// Indexes.
    fn folder_row(
        &self,
        key: String,
        depth: usize,
        open: bool,
        label: String,
        menu: Option<RailTarget>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let toggle = key.clone();
        let default = key.starts_with("collections:") || key.starts_with("indexes:");
        tree_row(format!("mongster-folder-{key}"), depth, Some(open), false)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.toggle_folder(toggle.clone(), default, cx)),
            )
            .when_some(menu, |row, target| {
                row.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_rail_menu(target.clone(), event.position, window, cx);
                    }),
                )
            })
            .child(
                icon(if open { "db-folder-open" } else { "db-folder" }, 15.)
                    .text_color(tree_ink(false)),
            )
            .child(row_label(label, 0.6, false))
            .into_any_element()
    }

    /// A database in the rail and, once open, Mongster's folders under it:
    /// Collections (with the system ones in their own folder), Functions and
    /// Users.
    #[allow(clippy::too_many_arguments)]
    fn push_database_rows(
        &self,
        id: &str,
        database: String,
        collections: Vec<String>,
        open: bool,
        depth: usize,
        selected: Option<&WorkspaceTab>,
        rows: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let sidebar = cx.global::<AppSettings>().sidebar;
        let (db_profile, db_name) = (id.to_owned(), database.clone());
        rows.push(
            tree_row(
                format!("mongster-database-{id}-{database}"),
                depth,
                Some(open),
                false,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.open_database(&db_profile, &db_name, cx);
                }),
            )
            .on_mouse_down(MouseButton::Right, {
                let target = RailTarget::Database(id.to_owned(), database.clone());
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_rail_menu(target.clone(), event.position, window, cx);
                })
            })
            .child(icon("db-database", 15.).text_color(tree_ink(false)))
            .child(row_label(database.clone(), 0.84, false))
            .child({
                let (reload_id, reload_db) = (id.to_owned(), database.clone());
                load_button(
                    format!("mongster-load-collections-{id}-{database}"),
                    "Load collections",
                    self.loading_databases
                        .contains(&(id.to_owned(), database.clone())),
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_databases
                            .insert((reload_id.clone(), reload_db.clone()));
                        this.refresh_collections(&reload_id, &reload_db, cx);
                    }),
                )
            })
            .into_any_element(),
        );
        if !open {
            return;
        }
        let loaded = self
            .collections
            .contains_key(&(id.to_owned(), database.clone()));
        let folder = format!("collections:{id}:{database}");
        let folder_open = self.folder_open(&folder, true);
        let label = if loaded {
            format!("Collections ({})", collections.len())
        } else {
            "Collections".to_owned()
        };
        rows.push(self.folder_row(folder, depth + 1, folder_open, label, None, cx));
        if folder_open {
            if !loaded {
                rows.push(note_row(depth + 2, "Loading collections…"));
            }
            let (system, user): (Vec<_>, Vec<_>) = collections
                .into_iter()
                .partition(|collection| collection.starts_with("system."));
            if !system.is_empty() && sidebar.system_collections {
                let folder = format!("system-colls:{id}:{database}");
                let open = self.folder_open(&folder, false);
                rows.push(self.folder_row(folder, depth + 2, open, "System".to_owned(), None, cx));
                if open {
                    for collection in system {
                        let key = (id.to_owned(), database.clone(), collection);
                        self.push_collection_rows(key, depth + 3, selected, rows, cx);
                    }
                }
            }
            for collection in user {
                let key = (id.to_owned(), database.clone(), collection);
                self.push_collection_rows(key, depth + 2, selected, rows, cx);
            }
        }
        let key = (id.to_owned(), database.clone());
        if sidebar.functions {
            self.push_function_rows(&key, depth + 1, rows, cx);
        }
        if sidebar.users {
            self.push_user_rows(&key, depth + 1, rows, cx);
        }
    }

    /// A collection: its row opens its documents and its caret its
    /// Indexes folder, as in Mongster.
    fn push_collection_rows(
        &self,
        key: CollectionKey,
        depth: usize,
        selected: Option<&WorkspaceTab>,
        rows: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let (id, database, collection) = key.clone();
        let tab = WorkspaceTab::Collection(id.clone(), database.clone(), collection.clone(), 0);
        // Any tab of the collection on screen marks its row.
        let is_selected = matches!(selected, Some(WorkspaceTab::Collection(p, d, c, _))
            if *p == id && *d == database && *c == collection);
        // With indexes hidden, a collection is a leaf: no caret, no folder.
        let indexes = cx.global::<AppSettings>().sidebar.indexes;
        let open = indexes && self.open_collections.contains(&key);
        let (toggle_key, menu_key) = (key.clone(), key.clone());
        let on_cursor = self.rail_cursor.as_ref() == Some(&key);
        self.rail_visible
            .borrow_mut()
            .push((key.clone(), rows.len()));
        rows.push(
            tree_row_with_caret(
                format!("mongster-collection-{id}-{database}-{collection}"),
                depth,
                indexes.then_some(open),
                is_selected,
                indexes.then(|| -> CaretClick {
                    Box::new(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.toggle_indexes(toggle_key.clone(), cx);
                    }))
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.click_collection(&tab, event.click_count, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let (profile, database, collection) = menu_key.clone();
                    this.open_rail_menu(
                        RailTarget::Collection(profile, database, collection),
                        event.position,
                        window,
                        cx,
                    );
                }),
            )
            .child(
                icon(
                    if is_selected {
                        "db-collection-open"
                    } else {
                        "db-collection"
                    },
                    15.,
                )
                .text_color(tree_ink(is_selected)),
            )
            .child(row_label(collection.clone(), 0.76, is_selected))
            // A long name is cut in the rail; the tooltip shows it whole.
            .tooltip(label_tooltip(collection.clone()))
            // The keyboard's place in the tree, while the tree has it.
            .when(on_cursor, |row| {
                row.bg(content(0.1))
                    .border_1()
                    .border_color(picked_accent().opacity(0.6))
            })
            .into_any_element(),
        );
        if !open {
            return;
        }
        let folder = format!("indexes:{id}:{database}:{collection}");
        let folder_open = self.folder_open(&folder, true);
        let label = match self.indexes.get(&key) {
            Some(indexes) => format!("Indexes ({})", indexes.len()),
            None => "Indexes".to_owned(),
        };
        let menu = RailTarget::Collection(id.clone(), database.clone(), collection.clone());
        rows.push(self.folder_row(folder, depth + 1, folder_open, label, Some(menu), cx));
        if folder_open {
            self.push_index_rows(&key, depth + 2, rows, cx);
        }
    }

    /// A database's Users folder, and its users with their roles once open.
    fn push_user_rows(
        &self,
        key: &(String, String),
        depth: usize,
        rows: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let folder = format!("users:{}:{}", key.0, key.1);
        let open = self.folder_open(&folder, false);
        let users = self.users.get(key);
        let label = match users {
            Some(users) => format!("Users ({})", users.len()),
            None => "Users".to_owned(),
        };
        let load = key.clone();
        rows.push(
            tree_row(
                format!("mongster-folder-{folder}"),
                depth,
                Some(open),
                false,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    let folder = format!("users:{}:{}", load.0, load.1);
                    this.toggle_folder(folder, false, cx);
                    this.load_users(load.clone(), cx);
                }),
            )
            .child(
                icon(if open { "db-folder-open" } else { "db-folder" }, 15.)
                    .text_color(tree_ink(false)),
            )
            .child(row_label(label, 0.6, false))
            .into_any_element(),
        );
        if !open {
            return;
        }
        match users {
            None => rows.push(note_row(depth + 1, "Loading users…")),
            Some(users) if users.is_empty() => rows.push(note_row(depth + 1, "No users.")),
            Some(users) => {
                for (user, roles) in users {
                    rows.push(
                        tree_row(
                            format!("mongster-user-{}-{}-{user}", key.0, key.1),
                            depth + 1,
                            None,
                            false,
                        )
                        .tooltip(label_tooltip(roles.clone()))
                        .child(icon("account-user", 14.).text_color(tree_ink(false)))
                        .child(row_label(user.clone(), 0.68, false).flex_none())
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(content(0.35))
                                .child(roles.clone()),
                        )
                        .into_any_element(),
                    );
                }
            }
        }
    }

    fn load_users(&mut self, key: (String, String), cx: &mut Context<Self>) {
        let Some(client) = self.clients.get(&key.0).cloned() else {
            return;
        };
        let database = key.1.clone();
        let task = cx
            .background_executor()
            .spawn(async move { mongo::users(&client, &database) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(users) => {
                        this.users.insert(key, users);
                    }
                    Err(error) => {
                        log::log(cx, Level::Error, format!("usersInfo {}: {error}", key.1));
                        this.users.insert(key, Vec::new());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A collection's indexes under it in the rail: each name, its keys
    /// and whether it is unique.
    fn push_index_rows(
        &self,
        key: &CollectionKey,
        depth: usize,
        rows: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let Some(indexes) = self.indexes.get(key) else {
            rows.push(note_row(depth, "Loading indexes…"));
            return;
        };
        for spec in indexes {
            let name = spec.get_str("name").unwrap_or_default().to_owned();
            let keys = spec
                .get_document("key")
                .map(|keys| bson_view::shell_value(&Bson::Document(keys.clone())))
                .unwrap_or_default()
                .replace(['\n', '\r'], " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let unique = spec.get_bool("unique").unwrap_or(false);
            let ttl = spec.contains_key("expireAfterSeconds");
            let target =
                RailTarget::Index(key.0.clone(), key.1.clone(), key.2.clone(), spec.clone());
            let edit = target.clone();
            rows.push(
                tree_row(
                    format!("mongster-index-{}-{}-{}-{name}", key.0, key.1, key.2),
                    depth,
                    None,
                    false,
                )
                .tooltip(label_tooltip(keys.clone()))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_rail_menu(target.clone(), event.position, window, cx);
                    }),
                )
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        // A double click edits it, as in Mongster.
                        if event.click_count() == 2
                            && let RailTarget::Index(_, _, _, spec) = &edit
                            && spec.get_str("name") != Ok("_id_")
                        {
                            this.run_rail_menu("edit-index", edit.clone(), window, cx);
                        }
                    }),
                )
                .child(icon("db-index", 14.).text_color(tree_ink(false)))
                .child(row_label(name, 0.68, false).flex_none().max_w(px(120.)))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .font_family(crate::fonts::mono())
                        .text_size(px(11.))
                        .text_color(content(0.35))
                        .child(keys),
                )
                .when(unique || ttl, |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .px(px(4.))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(content(0.15))
                            .text_size(px(9.))
                            .text_color(content(0.5))
                            .child(if unique { "UNIQUE" } else { "TTL" }),
                    )
                })
                .into_any_element(),
            );
        }
    }

    /// A database's Functions folder, and the functions in `system.js`
    /// under it once open.
    fn push_function_rows(
        &self,
        key: &(String, String),
        depth: usize,
        rows: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let open = self.open_functions.contains(key);
        let functions = self.functions.get(key);
        let label = match functions {
            Some(functions) => format!("Functions ({})", functions.len()),
            None => "Functions".to_owned(),
        };
        let (toggle, menu) = (key.clone(), key.clone());
        rows.push(
            tree_row(
                format!("mongster-functions-{}-{}", key.0, key.1),
                depth,
                Some(open),
                false,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.toggle_functions(toggle.clone(), cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let (profile, database) = menu.clone();
                    this.open_rail_menu(
                        RailTarget::Functions(profile, database),
                        event.position,
                        window,
                        cx,
                    );
                }),
            )
            .child(
                icon(if open { "db-folder-open" } else { "db-folder" }, 15.)
                    .text_color(tree_ink(false)),
            )
            .child(row_label(label, 0.6, false))
            .into_any_element(),
        );
        if !open {
            return;
        }
        let Some(functions) = functions else {
            rows.push(note_row(depth + 1, "Loading functions…"));
            return;
        };
        if functions.is_empty() {
            rows.push(note_row(
                depth + 1,
                "No functions. Right-click Functions to add one.",
            ));
        }
        for (name, code) in functions {
            let target =
                RailTarget::Function(key.0.clone(), key.1.clone(), name.clone(), code.clone());
            let edit = target.clone();
            rows.push(
                tree_row(
                    format!("mongster-function-{}-{}-{name}", key.0, key.1),
                    depth + 1,
                    None,
                    false,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.run_rail_menu("edit-function", edit.clone(), window, cx)
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_rail_menu(target.clone(), event.position, window, cx);
                    }),
                )
                .child(icon("code", 14.).text_color(tree_ink(false)))
                .child(row_label(name.clone(), 0.68, false))
                .into_any_element(),
            );
        }
    }

    /// Opens or closes a collection's indexes in the rail.
    fn toggle_indexes(&mut self, key: CollectionKey, cx: &mut Context<Self>) {
        if !self.open_collections.remove(&key) {
            self.open_collections.insert(key.clone());
            if !self.indexes.contains_key(&key) {
                self.load_indexes(key, cx);
            }
        }
        cx.notify();
    }

    fn load_indexes(&mut self, key: CollectionKey, cx: &mut Context<Self>) {
        let Some(client) = self.clients.get(&key.0).cloned() else {
            return;
        };
        let (database, collection) = (key.1.clone(), key.2.clone());
        let task = cx
            .background_executor()
            .spawn(async move { mongo::indexes(&client, &database, &collection) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(indexes) => {
                        this.indexes.insert(key, indexes);
                    }
                    Err(error) => log::log(
                        cx,
                        Level::Error,
                        format!("listIndexes {}.{}: {error}", key.1, key.2),
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens or closes a database's functions in the rail.
    fn toggle_functions(&mut self, key: (String, String), cx: &mut Context<Self>) {
        if !self.open_functions.remove(&key) {
            self.open_functions.insert(key.clone());
            if !self.functions.contains_key(&key) {
                self.load_functions(key, cx);
            }
        }
        cx.notify();
    }

    fn load_functions(&mut self, key: (String, String), cx: &mut Context<Self>) {
        let Some(client) = self.clients.get(&key.0).cloned() else {
            return;
        };
        let database = key.1.clone();
        let task = cx
            .background_executor()
            .spawn(async move { mongo::functions(&client, &database) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(functions) => {
                        this.functions.insert(key, functions);
                    }
                    Err(error) => {
                        log::log(cx, Level::Error, format!("functions {}: {error}", key.1))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Compass's "Connecting to…" notices at the bottom left, one per
    /// server being opened: a spinner, Cancel, a close button that only
    /// hides the notice, and a bar that runs while it waits.
    fn connecting_notices(&self, cx: &mut Context<Self>) -> AnyElement {
        let notices: Vec<AnyElement> = self
            .profiles
            .iter()
            .filter(|profile| {
                matches!(self.servers.get(&profile.id), Some(ServerState::Connecting))
                    && !self.hidden_connecting.contains(&profile.id)
            })
            .map(|profile| {
                let id = profile.id.clone();
                let (cancel_id, hide_id) = (id.clone(), id.clone());
                modal::card()
                    .w(px(320.))
                    .child(
                        div()
                            .relative()
                            .pl(px(14.))
                            .pr(px(10.))
                            .py(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(crate::pulse::looping(
                                gpui::SharedString::from(format!("mongster-connecting-spin-{id}")),
                                std::time::Duration::from_secs(1),
                                crate::pulse::Rate::Smooth,
                                |delta| {
                                    icon("refresh-cw", 16.)
                                        .text_color(content(0.85))
                                        .with_transformation(gpui::Transformation::rotate(
                                            gpui::percentage(delta),
                                        ))
                                },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(format!("Connecting to {}", profile.label())),
                            )
                            .child(
                                div()
                                    .id(format!("mongster-connecting-cancel-{id}"))
                                    .flex_shrink_0()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(0.85))
                                    .hover(|s| s.bg(content(0.08)))
                                    .child("CANCEL")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.cancel_connect(&cancel_id, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .id(format!("mongster-connecting-hide-{id}"))
                                    .flex_shrink_0()
                                    .size(px(20.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(content(0.08)))
                                    .child(icon("close", 12.).text_color(content(0.5)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.hidden_connecting.insert(hide_id.clone());
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        // The waiting bar: a short run of accent sliding
                        // along a faint track inside the card.
                        div()
                            .relative()
                            .mx(px(14.))
                            .mb(px(10.))
                            .h(px(2.))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(content(0.08))
                            .child(crate::pulse::looping(
                                gpui::SharedString::from(format!("mongster-connecting-bar-{id}")),
                                std::time::Duration::from_millis(1400),
                                crate::pulse::Rate::Smooth,
                                |delta| {
                                    // Clamped to the track at both ends.
                                    let start = (delta * 1.3 - 0.3).max(0.);
                                    let end = (delta * 1.3).min(1.);
                                    div()
                                        .absolute()
                                        .top_0()
                                        .h_full()
                                        .rounded_full()
                                        .left(gpui::relative(start))
                                        .w(gpui::relative((end - start).max(0.)))
                                        .bg(picked_accent())
                                },
                            )),
                    )
                    .into_any_element()
            })
            .collect();
        let failures: Vec<AnyElement> = self
            .profiles
            .iter()
            .filter(|profile| !self.hidden_connecting.contains(&profile.id))
            .filter_map(|profile| match self.servers.get(&profile.id) {
                Some(ServerState::Failed(error)) => Some((profile, error.clone())),
                _ => None,
            })
            .map(|(profile, error)| {
                let id = profile.id.clone();
                let (review_id, hide_id) = (id.clone(), id.clone());
                modal::card()
                    .w(px(340.))
                    .child(
                        div()
                            .relative()
                            .pl(px(14.))
                            .pr(px(10.))
                            .py(px(12.))
                            .flex()
                            .items_start()
                            .gap(px(12.))
                            .child(
                                icon("alert-triangle", 18.)
                                    .mt(px(2.))
                                    .flex_shrink_0()
                                    .text_color(rgb(0xE06C75)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(profile.label()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .line_height(px(17.))
                                            .text_color(content(0.7))
                                            .child(error),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .items_end()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .id(format!("mongster-failed-hide-{id}"))
                                            .size(px(20.))
                                            .rounded(px(6.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(content(0.08)))
                                            .child(icon("close", 12.).text_color(content(0.5)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.hidden_connecting.insert(hide_id.clone());
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id(format!("mongster-failed-review-{id}"))
                                            .px(px(10.))
                                            .py(px(3.))
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(content(0.25))
                                            .cursor_pointer()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(content(0.9))
                                            .hover(|s| s.bg(content(0.08)))
                                            .child("Review")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.hidden_connecting.insert(review_id.clone());
                                                this.edit_connection(&review_id, cx);
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        let notices: Vec<AnyElement> = notices.into_iter().chain(failures).collect();
        if notices.is_empty() {
            return div().into_any_element();
        }
        div()
            .absolute()
            .left(px(16.))
            .bottom(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(notices)
            .into_any_element()
    }

    /// Stops opening a server: its late answer is dropped, and its page
    /// closes.
    fn cancel_connect(&mut self, id: &str, cx: &mut Context<Self>) {
        self.disconnect(id, cx);
        self.retain_tabs(|tab| !matches!(tab, WorkspaceTab::Connection(open) if open == id));
        cx.notify();
    }

    /// Compass's split button on a connection that is not open: Connect,
    /// and an arrow for the connection's menu (Connect in New Window, Edit,
    /// Remove…). Shown while the row is hovered or its menu is open.
    fn connect_button(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let menu_open = matches!(
            &self.rail_menu,
            Some((_, _, RailTarget::Connection(open))) if open == id
        );
        let (connect_id, menu_id) = (id.to_owned(), id.to_owned());
        div()
            .flex()
            .flex_shrink_0()
            .h(px(20.))
            .rounded(px(5.))
            .border_1()
            .border_color(content(0.3))
            .overflow_hidden()
            .when(!menu_open, |d| {
                d.opacity(0.)
                    .group_hover("mongster-tree-row", |s| s.opacity(1.))
            })
            .child(
                div()
                    .id(format!("mongster-connect-{id}"))
                    .px(px(7.))
                    .h_full()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.85))
                    .hover(|s| s.bg(content(0.1)))
                    .child("CONNECT")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.connect_by_id(&connect_id, cx);
                        }),
                    ),
            )
            .child(
                div()
                    .id(format!("mongster-connect-options-{id}"))
                    .w(px(18.))
                    .h_full()
                    .border_l_1()
                    .border_color(content(0.3))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(menu_open, |d| d.bg(content(0.1)))
                    .hover(|s| s.bg(content(0.1)))
                    .child(icon("caret-down", 10.).text_color(content(0.7)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_rail_menu(
                                RailTarget::Connection(menu_id.clone()),
                                event.position,
                                window,
                                cx,
                            );
                        }),
                    ),
            )
            .into_any_element()
    }

    /// Opens one of My Queries' selects under the pointer.
    pub(crate) fn open_queries_select(
        &mut self,
        which: super::my_queries::Select,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_rail_menu(RailTarget::QueriesSelect(which), position, window, cx);
    }

    /// Turns My Queries' order around.
    pub(crate) fn flip_queries_order(&mut self, cx: &mut Context<Self>) {
        self.queries_filters.ascending = !self.queries_filters.ascending;
        cx.notify();
    }

    /// The connected servers that hold `database`, in the rail's order.
    fn servers_with(&self, database: &str) -> Vec<String> {
        self.profiles
            .iter()
            .filter(|profile| {
                matches!(
                    self.servers.get(&profile.id),
                    Some(ServerState::Ready(databases)) if databases.iter().any(|d| d == database)
                )
            })
            .map(|profile| profile.id.clone())
            .collect()
    }

    /// A query picked in My Queries: it runs on the one connected server
    /// that holds its database, asks which when several do, and says what
    /// to do when none does.
    pub(crate) fn run_saved_query(
        &mut self,
        query: super::collection_view::SavedQuery,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let servers = self.servers_with(&query.database);
        match servers.as_slice() {
            [] => {
                self.my_queries_note = Some(format!(
                    "Connect to a server that holds the database {} to run {}.",
                    query.database, query.name
                ));
                cx.notify();
            }
            [id] => {
                let id = id.clone();
                self.run_saved_on(&id, &query, cx);
            }
            _ => self.open_rail_menu(RailTarget::RunSaved(query), position, window, cx),
        }
    }

    /// Opens the query's collection on `profile` and runs it there.
    fn run_saved_on(
        &mut self,
        profile: &str,
        query: &super::collection_view::SavedQuery,
        cx: &mut Context<Self>,
    ) {
        self.my_queries_note = None;
        self.open_tab(
            WorkspaceTab::Collection(
                profile.to_owned(),
                query.database.clone(),
                query.collection.clone(),
                0,
            ),
            cx,
        );
        let pane = self.panes[self.focused].id;
        if let Some(view) =
            self.collection_view(pane, profile, &query.database, &query.collection, 0, cx)
        {
            view.update(cx, |view, cx| view.run_saved(query, cx));
        }
    }

    /// Opens a connection in this window and shows its page.
    fn connect_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(profile) = self.profiles.iter().find(|p| p.id == id).cloned() {
            self.open_tab(WorkspaceTab::Connection(id.to_owned()), cx);
            self.connect(profile, cx);
        }
    }

    /// Opens a new Mongster window and connects there.
    fn connect_in_new_window(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(profile) = self.profiles.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        match crate::open_window(self.store.clone(), cx) {
            Ok(window) => {
                let id = id.to_owned();
                let _ = window.update(cx, |shell, _, cx| {
                    shell.open_tab(WorkspaceTab::Connection(id), cx);
                    shell.connect(profile, cx);
                });
            }
            Err(error) => log::log(
                cx,
                Level::Error,
                format!("Cannot open a new window: {error}"),
            ),
        }
    }

    /// Keys in the rail's tree, as Robo 3T's: a letter moves to the next
    /// collection on screen whose name starts with it, letters typed in
    /// quick succession narrow that down (or reach the closest name when
    /// none starts with all of them), the arrows move between
    /// collections, Enter opens the one the keyboard is on and Escape lets
    /// it go.
    fn rail_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        let visible: Vec<CollectionKey> = self
            .rail_visible
            .borrow()
            .iter()
            .map(|(key, _)| key.clone())
            .collect();
        let at = self
            .rail_cursor
            .as_ref()
            .and_then(|cursor| visible.iter().position(|key| key == cursor));
        let target = match keystroke.key.as_str() {
            "down" => match at {
                Some(at) => visible.get(at + 1).or(visible.get(at)),
                None => visible.first(),
            }
            .cloned(),
            "up" => match at {
                Some(at) => visible.get(at.saturating_sub(1)),
                None => visible.last(),
            }
            .cloned(),
            "enter" => {
                // Enter opens a tab, as a double click does.
                if let Some((profile, database, collection)) = self.rail_cursor.clone() {
                    self.open_collection_copy(profile, database, collection, cx);
                    cx.stop_propagation();
                }
                return;
            }
            "escape" => {
                self.rail_cursor = None;
                self.type_ahead = (String::new(), None);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            _ => {
                let Some(typed) = keystroke
                    .key_char
                    .as_deref()
                    .filter(|text| text.chars().count() == 1)
                    .filter(|text| !text.chars().all(char::is_control))
                    .map(str::to_lowercase)
                else {
                    return;
                };
                let now = Instant::now();
                let (buffer, last) = &mut self.type_ahead;
                if last.is_none_or(|last| now.duration_since(last) > Duration::from_millis(1000)) {
                    buffer.clear();
                }
                buffer.push_str(&typed);
                *last = Some(now);
                let first = buffer.chars().next().unwrap_or_default();
                // One letter, or the same letter again and again, steps to
                // the next match; more letters narrow down from where the
                // keyboard is.
                let (prefix, from) = if buffer.chars().all(|c| c == first) {
                    (first.to_string(), at.map_or(0, |at| at + 1))
                } else {
                    (buffer.clone(), at.unwrap_or(0))
                };
                // From the keyboard's place on, wrapping round: the first
                // name starting with what was typed, else the closest one,
                // the name sharing the longest start with it.
                let ordered = || visible.iter().skip(from).chain(visible.iter().take(from));
                ordered()
                    .find(|key| key.2.to_lowercase().starts_with(&prefix))
                    .or_else(|| {
                        let shared = |key: &CollectionKey| {
                            key.2
                                .to_lowercase()
                                .chars()
                                .zip(prefix.chars())
                                .take_while(|(a, b)| a == b)
                                .count()
                        };
                        let best = ordered().map(shared).max().filter(|&n| n > 0)?;
                        ordered().find(|key| shared(key) == best)
                    })
                    .cloned()
            }
        };
        cx.stop_propagation();
        if let Some(target) = target {
            self.rail_cursor = Some(target);
            self.rail_reveal = true;
            cx.notify();
        }
    }

    /// A saved connection's menu (Connect, Edit, Remove…), the same one its
    /// row in the rail opens; the welcome page's cards open it too.
    pub(crate) fn open_connection_menu(
        &mut self,
        id: &str,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_rail_menu(RailTarget::Connection(id.to_owned()), position, window, cx);
    }

    /// Mongster's right-click menus in the rail: a collection's, an index's,
    /// the functions folder's and a function's.
    fn open_rail_menu(
        &mut self,
        target: RailTarget,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items: Vec<MenuItem> = match &target {
            RailTarget::QueriesSelect(which) => {
                use super::my_queries::{Select, Sort};
                let saved = super::collection_view::saved_queries(cx);
                let filters = &self.queries_filters;
                // The chosen option carries a check.
                let choice = |id: String, label: String, on: bool| -> MenuItem {
                    let action = MenuAction::new(id, label);
                    if on { action.icon("check") } else { action }.into()
                };
                match which {
                    Select::Database => {
                        let mut names: Vec<String> =
                            saved.iter().map(|q| q.database.clone()).collect();
                        names.sort();
                        names.dedup();
                        std::iter::once(choice(
                            "db:".into(),
                            "All databases".into(),
                            filters.database.is_none(),
                        ))
                        .chain(names.into_iter().map(|name| {
                            let on = filters.database.as_ref() == Some(&name);
                            choice(format!("db:{name}"), name, on)
                        }))
                        .collect()
                    }
                    Select::Collection => {
                        let mut names: Vec<String> = saved
                            .iter()
                            .filter(|q| filters.database.as_ref() == Some(&q.database))
                            .map(|q| q.collection.clone())
                            .collect();
                        names.sort();
                        names.dedup();
                        std::iter::once(choice(
                            "coll:".into(),
                            "All collections".into(),
                            filters.collection.is_none(),
                        ))
                        .chain(names.into_iter().map(|name| {
                            let on = filters.collection.as_ref() == Some(&name);
                            choice(format!("coll:{name}"), name, on)
                        }))
                        .collect()
                    }
                    Select::Sort => Sort::ALL
                        .iter()
                        .map(|sort| {
                            choice(
                                format!("sort:{}", sort.id()),
                                sort.label().into(),
                                filters.sort == *sort,
                            )
                        })
                        .collect(),
                }
            }
            RailTarget::RunSaved(query) => std::iter::once(MenuItem::Header(
                format!("Run on {}", query.database).into(),
            ))
            .chain(self.servers_with(&query.database).into_iter().map(|id| {
                let label = self
                    .profiles
                    .iter()
                    .find(|profile| profile.id == id)
                    .map(|profile| profile.label())
                    .unwrap_or_default();
                MenuAction::new(format!("run-on:{id}"), label)
                    .icon("db-server-open")
                    .into()
            }))
            .collect(),
            RailTarget::Connection(id) => {
                let state = self.servers.get(id);
                let connected = matches!(state, Some(ServerState::Ready(_)));
                let connecting = matches!(state, Some(ServerState::Connecting));
                let mut items: Vec<MenuItem> = vec![
                    MenuAction::new("connect", if connected { "Reconnect" } else { "Connect" })
                        .icon("refresh-cw")
                        .disabled(connecting)
                        .into(),
                ];
                if !connected && !connecting {
                    items.push(
                        MenuAction::new("connect-new-window", "Connect in New Window")
                            .icon("external-link")
                            .into(),
                    );
                }
                items.extend([
                    // A failed connection leaves the rail the same way.
                    MenuAction::new("disconnect", "Disconnect")
                        .icon("logout-01")
                        .disabled(state.is_none())
                        .into(),
                    MenuAction::new("edit-connection", "Edit Connection…")
                        .icon("pencil-edit")
                        .into(),
                    MenuItem::Separator,
                    MenuAction::new("create-database", "Create Database…")
                        .icon("plus")
                        .disabled(!connected)
                        .into(),
                    MenuItem::Separator,
                    MenuAction::new("remove-connection", "Remove Connection…")
                        .icon("trash")
                        .danger()
                        .into(),
                ]);
                items
            }
            RailTarget::Database(_, database) => {
                // The server's own databases are not for dropping.
                let system = SYSTEM_DATABASES.contains(&database.as_str()) || database == "config";
                vec![
                    MenuAction::new("create-collection", "Create Collection…")
                        .icon("plus")
                        .into(),
                    MenuAction::new("refresh-database", "Refresh")
                        .icon("refresh-cw")
                        .into(),
                    MenuItem::Separator,
                    MenuAction::new("drop-database", "Drop Database…")
                        .icon("trash")
                        .disabled(system)
                        .danger()
                        .into(),
                ]
            }
            RailTarget::Collection(_, _, collection) => {
                let system = collection.starts_with("system.");
                vec![
                    MenuAction::new("open", "Open").icon("folder-open").into(),
                    MenuAction::new("open-new-tab", "Open in New Tab")
                        .icon("plus")
                        .into(),
                    MenuAction::new("open-aggregations", "Aggregations")
                        .icon("filter")
                        .into(),
                    MenuAction::new("open-schema", "Schema")
                        .icon("folder-tree")
                        .into(),
                    MenuAction::new("open-validation", "Validation")
                        .icon("shield-alert")
                        .into(),
                    MenuItem::Separator,
                    MenuAction::new("add-index", "Add Index…")
                        .icon("plus")
                        .into(),
                    MenuAction::new("refresh-indexes", "Refresh Indexes")
                        .icon("refresh-cw")
                        .into(),
                    MenuItem::Separator,
                    MenuAction::new("rename-collection", "Rename Collection…")
                        .icon("pencil-edit")
                        .disabled(system)
                        .into(),
                    MenuAction::new("drop-collection", "Drop Collection…")
                        .icon("trash")
                        .disabled(system)
                        .danger()
                        .into(),
                ]
            }
            RailTarget::Index(_, _, _, spec) => {
                // Every collection needs its `_id` index.
                let fixed = spec.get_str("name") == Ok("_id_");
                vec![
                    MenuAction::new("edit-index", "Edit Index…")
                        .icon("pencil-edit")
                        .disabled(fixed)
                        .into(),
                    MenuAction::new("copy-index", "Copy Index")
                        .icon("response-copy")
                        .into(),
                    MenuItem::Separator,
                    MenuAction::new("drop-index", "Drop Index…")
                        .icon("trash")
                        .disabled(fixed)
                        .danger()
                        .into(),
                ]
            }
            RailTarget::Functions(..) => vec![
                MenuAction::new("add-function", "Add Function…")
                    .icon("plus")
                    .into(),
                MenuAction::new("refresh-functions", "Refresh")
                    .icon("refresh-cw")
                    .into(),
            ],
            RailTarget::Function(..) => vec![
                MenuAction::new("edit-function", "Edit Function…")
                    .icon("pencil-edit")
                    .into(),
                MenuItem::Separator,
                MenuAction::new("remove-function", "Remove Function…")
                    .icon("trash")
                    .danger()
                    .into(),
            ],
        };
        let menu = cx.new(|cx| Menu::new("Mongster", items, window, cx));
        self._rail_menu_events =
            Some(
                cx.subscribe_in(&menu, window, |this, _, event: &MenuEvent, window, cx| {
                    let Some((_, _, target)) = this.rail_menu.take() else {
                        return;
                    };
                    this._rail_menu_events = None;
                    if let MenuEvent::Picked(id, _) = event {
                        this.run_rail_menu(id, target, window, cx);
                    }
                    cx.notify();
                }),
            );
        self.rail_menu = Some((menu, position, target));
        cx.notify();
    }

    fn run_rail_menu(
        &mut self,
        id: &str,
        target: RailTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (id, target) {
            ("connect", RailTarget::Connection(id)) => {
                if let Some(profile) = self.profiles.iter().find(|p| p.id == id).cloned() {
                    self.disconnect(&id, cx);
                    self.open_tab(WorkspaceTab::Connection(id), cx);
                    self.connect(profile, cx);
                }
            }
            (picked, RailTarget::QueriesSelect(_)) => {
                let filters = &mut self.queries_filters;
                if let Some(name) = picked.strip_prefix("db:") {
                    let name = (!name.is_empty()).then(|| name.to_owned());
                    if filters.database != name {
                        filters.collection = None;
                    }
                    filters.database = name;
                } else if let Some(name) = picked.strip_prefix("coll:") {
                    filters.collection = (!name.is_empty()).then(|| name.to_owned());
                } else if let Some(id) = picked.strip_prefix("sort:")
                    && let Some(sort) = super::my_queries::Sort::ALL
                        .iter()
                        .find(|sort| sort.id() == id)
                {
                    filters.sort = *sort;
                    // Newest first is what one wants from Last modified.
                    filters.ascending = *sort != super::my_queries::Sort::Modified;
                }
                cx.notify();
            }
            (picked, RailTarget::RunSaved(query)) if picked.starts_with("run-on:") => {
                self.run_saved_on(&picked["run-on:".len()..], &query, cx)
            }
            ("connect-new-window", RailTarget::Connection(id)) => {
                self.connect_in_new_window(&id, cx)
            }
            ("disconnect", RailTarget::Connection(id)) => self.disconnect(&id, cx),
            ("edit-connection", RailTarget::Connection(id)) => self.edit_connection(&id, cx),
            ("create-database", RailTarget::Connection(id)) => {
                self.open_database_dialog(id, NameKind::CreateDatabase, window, cx)
            }
            ("create-collection", RailTarget::Database(profile, database)) => self
                .open_database_dialog(profile, NameKind::CreateCollection { database }, window, cx),
            ("refresh-database", RailTarget::Database(profile, database)) => {
                self.refresh_collections(&profile, &database, cx)
            }
            ("rename-collection", RailTarget::Collection(profile, database, collection)) => self
                .open_database_dialog(
                    profile,
                    NameKind::RenameCollection {
                        database,
                        collection,
                    },
                    window,
                    cx,
                ),
            ("open", RailTarget::Collection(profile, database, collection)) => self.open_tab(
                WorkspaceTab::Collection(profile, database, collection, 0),
                cx,
            ),
            ("open-new-tab", RailTarget::Collection(profile, database, collection)) => {
                self.open_collection_copy(profile, database, collection, cx)
            }
            (
                "open-aggregations" | "open-schema" | "open-validation",
                RailTarget::Collection(profile, database, collection),
            ) => {
                let page = match id {
                    "open-aggregations" => CollectionPage::Aggregations,
                    "open-schema" => CollectionPage::Schema,
                    _ => CollectionPage::Validation,
                };
                self.open_tab(
                    WorkspaceTab::Collection(
                        profile.clone(),
                        database.clone(),
                        collection.clone(),
                        0,
                    ),
                    cx,
                );
                let pane = self.panes[self.focused].id;
                if let Some(view) =
                    self.collection_view(pane, &profile, &database, &collection, 0, cx)
                {
                    view.update(cx, |view, cx| view.open_page(page, cx));
                }
            }
            ("add-index", RailTarget::Collection(profile, database, collection)) => {
                let kind = ObjectKind::Index {
                    collection,
                    original: None,
                };
                self.open_object_dialog(kind, profile, database, None, window, cx);
            }
            ("refresh-indexes", RailTarget::Collection(profile, database, collection)) => {
                let key = (profile, database, collection);
                self.open_collections.insert(key.clone());
                self.load_indexes(key, cx);
            }
            ("edit-index", RailTarget::Index(profile, database, collection, spec)) => {
                let kind = ObjectKind::Index {
                    collection,
                    original: Some(spec),
                };
                self.open_object_dialog(kind, profile, database, None, window, cx);
            }
            ("copy-index", RailTarget::Index(_, _, _, spec)) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(bson_view::shell_value(
                    &Bson::Document(spec),
                )));
            }
            ("add-function", RailTarget::Functions(profile, database)) => {
                let kind = ObjectKind::Function { original: None };
                self.open_object_dialog(kind, profile, database, None, window, cx);
            }
            ("refresh-functions", RailTarget::Functions(profile, database)) => {
                let key = (profile, database);
                self.open_functions.insert(key.clone());
                self.load_functions(key, cx);
            }
            ("edit-function", RailTarget::Function(profile, database, name, code)) => {
                let kind = ObjectKind::Function {
                    original: Some(name),
                };
                self.open_object_dialog(kind, profile, database, Some(code), window, cx);
            }
            (
                "drop-index" | "remove-function" | "remove-connection" | "drop-database"
                | "drop-collection",
                target,
            ) => {
                // Dropping a database or a collection takes its name, typed.
                if let Some(name) = typed_name(&target) {
                    let input =
                        cx.new(|cx| Input::field("Name to confirm", name, content(0.25), cx));
                    window.focus(&input.focus_handle(cx), cx);
                    self._confirm_input_events = vec![
                        cx.subscribe(&input, |_, _, _: &Changed, cx| cx.notify()),
                        cx.subscribe(&input, |this, _, _: &Submitted, cx| this.confirm_drop(cx)),
                    ];
                    self.confirm_input = Some(input);
                } else {
                    self.confirm_input = None;
                    self._confirm_input_events.clear();
                }
                self.confirm = Some(target);
                cx.notify();
            }
            _ => {}
        }
    }

    /// Whether the name typed for a drop matches what it drops; drops that
    /// ask for no name always do.
    fn confirm_typed(&self, cx: &App) -> bool {
        let Some(name) = self.confirm.as_ref().and_then(typed_name) else {
            return true;
        };
        self.confirm_input
            .as_ref()
            .is_some_and(|input| input.read(cx).content.trim() == name)
    }

    fn open_object_dialog(
        &mut self,
        kind: ObjectKind,
        profile: String,
        database: String,
        code: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = cx.new(|cx| ObjectDialog::new(kind, database.clone(), code, window, cx));
        let (event_profile, event_database) = (profile.clone(), database.clone());
        self._object_events = Some(cx.subscribe(
            &dialog,
            move |this, dialog, event: &ObjectEvent, cx| {
                let (profile, database) = (event_profile.clone(), event_database.clone());
                match event {
                    ObjectEvent::Dismiss => this.close_object_dialog(cx),
                    ObjectEvent::SaveIndex {
                        collection,
                        original,
                        spec,
                    } => this.save_index(
                        (profile, database, collection.clone()),
                        original.clone(),
                        spec.clone(),
                        dialog,
                        cx,
                    ),
                    ObjectEvent::SaveFunction {
                        original,
                        name,
                        code,
                    } => this.save_function(
                        (profile, database),
                        original.clone(),
                        name.clone(),
                        code.clone(),
                        dialog,
                        cx,
                    ),
                }
            },
        ));
        self.object_dialog = Some((dialog, profile, database));
        cx.notify();
    }

    fn close_object_dialog(&mut self, cx: &mut Context<Self>) {
        self.object_dialog = None;
        self._object_events = None;
        cx.notify();
    }

    /// Creates an index, or replaces the edited one, then reads the
    /// collection's indexes again. A failure stays in the dialog.
    fn save_index(
        &mut self,
        key: CollectionKey,
        original: Option<Document>,
        spec: Document,
        dialog: Entity<ObjectDialog>,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.clients.get(&key.0).cloned() else {
            return;
        };
        let described = format!(
            "{} {}.{} {}",
            if original.is_some() {
                "replaceIndex"
            } else {
                "createIndexes"
            },
            key.1,
            key.2,
            bson_view::shell_value(&Bson::Document(spec.clone())).replace(['\n', '\r'], " ")
        );
        let (database, collection) = (key.1.clone(), key.2.clone());
        let task = cx.background_executor().spawn(async move {
            match original {
                Some(original) => {
                    mongo::replace_index(&client, &database, &collection, &original, spec)
                }
                None => mongo::create_index(&client, &database, &collection, spec),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    log::log(cx, Level::Info, described);
                    this.close_object_dialog(cx);
                    this.open_collections.insert(key.clone());
                    this.load_indexes(key, cx);
                }
                Err(error) => {
                    log::log(cx, Level::Error, format!("{described}: {error}"));
                    dialog.update(cx, |dialog, cx| dialog.fail(error, cx));
                }
            });
        })
        .detach();
    }

    fn save_function(
        &mut self,
        key: (String, String),
        original: Option<String>,
        name: String,
        code: String,
        dialog: Entity<ObjectDialog>,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.clients.get(&key.0).cloned() else {
            return;
        };
        let described = format!("save function {}.system.js '{name}'", key.1);
        let database = key.1.clone();
        let task = cx.background_executor().spawn(async move {
            mongo::save_function(&client, &database, original.as_deref(), &name, &code)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    log::log(cx, Level::Info, described);
                    this.close_object_dialog(cx);
                    this.open_functions.insert(key.clone());
                    this.load_functions(key, cx);
                }
                Err(error) => {
                    log::log(cx, Level::Error, format!("{described}: {error}"));
                    dialog.update(cx, |dialog, cx| dialog.fail(error, cx));
                }
            });
        })
        .detach();
    }

    /// Drops the index or removes the function waiting for confirmation.
    fn confirm_drop(&mut self, cx: &mut Context<Self>) {
        // The second step: nothing is dropped until its name is typed.
        if !self.confirm_typed(cx) {
            return;
        }
        let Some(target) = self.confirm.take() else {
            return;
        };
        self.confirm_input = None;
        self._confirm_input_events.clear();
        cx.notify();
        match target {
            RailTarget::Connection(id) => self.remove_connection(&id, cx),
            RailTarget::Database(profile, database) => self.drop_database(profile, database, cx),
            RailTarget::Collection(profile, database, collection) => {
                self.drop_collection(profile, database, collection, cx)
            }
            RailTarget::Index(profile, database, collection, spec) => {
                let Some(client) = self.clients.get(&profile).cloned() else {
                    return;
                };
                let name = spec.get_str("name").unwrap_or_default().to_owned();
                let described = format!("dropIndex {database}.{collection} '{name}'");
                let key = (profile, database.clone(), collection.clone());
                let task = cx.background_executor().spawn(async move {
                    mongo::drop_index(&client, &database, &collection, &name)
                });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| {
                        match result {
                            Ok(()) => log::log(cx, Level::Info, described),
                            Err(error) => {
                                log::log(cx, Level::Error, format!("{described}: {error}"))
                            }
                        }
                        this.load_indexes(key, cx);
                    });
                })
                .detach();
            }
            RailTarget::Function(profile, database, name, _) => {
                let Some(client) = self.clients.get(&profile).cloned() else {
                    return;
                };
                let described = format!("remove function {database}.system.js '{name}'");
                let key = (profile, database.clone());
                let task = cx
                    .background_executor()
                    .spawn(async move { mongo::remove_function(&client, &database, &name) });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| {
                        match result {
                            Ok(()) => log::log(cx, Level::Info, described),
                            Err(error) => {
                                log::log(cx, Level::Error, format!("{described}: {error}"))
                            }
                        }
                        this.load_functions(key, cx);
                    });
                })
                .detach();
            }
            _ => {}
        }
    }

    /// Closes every connection and database in the rail.
    fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.open_connections.clear();
        self.open_databases.clear();
        cx.notify();
    }

    /// Opens a saved connection from the welcome page: its tab, its tree in
    /// the rail and, if it is not open yet, the server itself.
    pub(crate) fn open_connection(&mut self, id: &str, cx: &mut Context<Self>) {
        self.open_tab(WorkspaceTab::Connection(id.to_owned()), cx);
        if !self.open_connections.contains(id) {
            self.toggle_connection(id, cx);
        }
    }

    /// Opens or closes a connection's databases in the rail.
    /// Reads a server's databases with their sizes and counts, for its
    /// page's table, and refreshes the rail's list with them.
    fn load_database_overview(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(client) = self.clients.get(id).cloned() else {
            return;
        };
        if !self.loading_servers.insert(id.to_owned()) {
            return;
        }
        cx.notify();
        let id = id.to_owned();
        let task = cx
            .background_executor()
            .spawn(async move { mongo::database_overview(&client) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.loading_servers.remove(&id);
                cx.notify();
            });
            let _ = this.update(cx, |this, cx| match result {
                // Disconnected meanwhile: nothing to show it on.
                _ if !matches!(this.servers.get(&id), Some(ServerState::Ready(_))) => {}
                Ok(infos) => {
                    let names: Vec<String> = infos.iter().map(|info| info.name.clone()).collect();
                    this.servers
                        .insert(id.clone(), ServerState::Ready(names.clone()));
                    if let Some(client) = this.clients.get(&id).cloned() {
                        cx.global::<LiveState>().connect(&id, client, names);
                    }
                    this.database_infos.insert(id.clone(), infos);
                    cx.notify();
                }
                Err(error) => log::log(cx, Level::Error, format!("listDatabases: {error}")),
            });
        })
        .detach();
    }

    fn open_database_dialog(
        &mut self,
        id: String,
        kind: NameKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = cx.new(|cx| DatabaseDialog::new(kind, window, cx));
        self._database_events = Some(cx.subscribe(&dialog, |this, dialog, event, cx| {
            if matches!(event, DatabaseEvent::Dismiss) {
                return this.close_database_dialog(cx);
            }
            let Some((_, id)) = this.database_dialog.clone() else {
                return;
            };
            let Some(client) = this.clients.get(&id).cloned() else {
                dialog.update(cx, |dialog, cx| {
                    dialog.fail("The server is not connected.".to_owned(), cx)
                });
                return;
            };
            // What to run, what the log says, and what changed.
            let (database, described, renamed, task) = match event {
                DatabaseEvent::Create {
                    database,
                    collection,
                } => {
                    let (db, name) = (database.clone(), collection.clone());
                    (
                        database.clone(),
                        format!("createCollection {database}.{collection}"),
                        None,
                        cx.background_executor()
                            .spawn(async move { mongo::create_database(&client, &db, &name) }),
                    )
                }
                DatabaseEvent::Rename { database, from, to } => {
                    let (db, old, new) = (database.clone(), from.clone(), to.clone());
                    (
                        database.clone(),
                        format!("renameCollection {database}.{from} to {to}"),
                        Some(from.clone()),
                        cx.background_executor().spawn(async move {
                            mongo::rename_collection(&client, &db, &old, &new)
                        }),
                    )
                }
                DatabaseEvent::Dismiss => return,
            };
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| match result {
                    Ok(()) => {
                        log::log(cx, Level::Info, described);
                        this.close_database_dialog(cx);
                        if let Some(old) = renamed {
                            this.forget_collection(&id, &database, &old);
                        }
                        this.open_connections.insert(id.clone());
                        this.open_databases.insert((id.clone(), database.clone()));
                        this.refresh_collections(&id, &database, cx);
                        this.load_database_overview(&id, cx);
                    }
                    Err(error) => {
                        log::log(cx, Level::Error, format!("{described}: {error}"));
                        dialog.update(cx, |dialog, cx| dialog.fail(error, cx));
                    }
                });
            })
            .detach();
        }));
        self.database_dialog = Some((dialog, id));
        cx.notify();
    }

    /// Reads a database's collections again, for the tree.
    fn refresh_collections(&mut self, id: &str, database: &str, cx: &mut Context<Self>) {
        let Some(client) = self.clients.get(id).cloned() else {
            return;
        };
        let key = (id.to_owned(), database.to_owned());
        if !self.loading_databases.insert(key.clone()) {
            return;
        }
        cx.notify();
        let database = database.to_owned();
        let task = cx
            .background_executor()
            .spawn(async move { mongo::collections(&client, &database) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.loading_databases.remove(&key);
                cx.notify();
            });
            let _ = this.update(cx, |this, cx| match result {
                Ok(collections) => {
                    this.collections.insert(key, collections);
                    cx.notify();
                }
                Err(error) => log::log(cx, Level::Error, format!("listCollections: {error}")),
            });
        })
        .detach();
    }

    /// Drops what the shell keeps of a collection that is gone: its tab,
    /// its documents view and its indexes.
    fn forget_collection(&mut self, id: &str, database: &str, collection: &str) {
        let key = (id.to_owned(), database.to_owned(), collection.to_owned());
        self.indexes.remove(&key);
        self.open_collections.remove(&key);
        self.retain_tabs(|tab| {
            !matches!(tab, WorkspaceTab::Collection(p, d, c, _)
                if p == id && d == database && c == collection)
        });
    }

    fn drop_collection(
        &mut self,
        id: String,
        database: String,
        collection: String,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.clients.get(&id).cloned() else {
            return;
        };
        let described = format!("drop {database}.{collection}");
        let task = cx.background_executor().spawn({
            let (database, collection) = (database.clone(), collection.clone());
            async move { mongo::drop_collection(&client, &database, &collection) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    log::log(cx, Level::Info, described);
                    this.forget_collection(&id, &database, &collection);
                    this.refresh_collections(&id, &database, cx);
                    this.load_database_overview(&id, cx);
                    cx.notify();
                }
                Err(error) => log::log(cx, Level::Error, format!("{described}: {error}")),
            });
        })
        .detach();
    }

    fn drop_database(&mut self, id: String, database: String, cx: &mut Context<Self>) {
        let Some(client) = self.clients.get(&id).cloned() else {
            return;
        };
        let described = format!("dropDatabase {database}");
        let task = cx.background_executor().spawn({
            let database = database.clone();
            async move { mongo::drop_database(&client, &database) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    log::log(cx, Level::Info, described);
                    let key = (id.clone(), database.clone());
                    this.collections.remove(&key);
                    this.open_databases.remove(&key);
                    this.functions.remove(&key);
                    this.open_functions.remove(&key);
                    this.users.remove(&key);
                    this.indexes
                        .retain(|(p, d, _), _| !(*p == id && *d == database));
                    this.open_collections
                        .retain(|(p, d, _)| !(*p == id && *d == database));
                    this.retain_tabs(|tab| {
                        !matches!(tab, WorkspaceTab::Collection(p, d, _, _)
                            if *p == id && *d == database)
                    });
                    this.load_database_overview(&id, cx);
                    cx.notify();
                }
                Err(error) => log::log(cx, Level::Error, format!("{described}: {error}")),
            });
        })
        .detach();
    }

    fn close_database_dialog(&mut self, cx: &mut Context<Self>) {
        self.database_dialog = None;
        self._database_events = None;
        cx.notify();
    }

    /// A server's page once it is open, as Compass draws it: its databases
    /// in a table sorted by any column, with Create database and Refresh.
    fn database_table(
        &mut self,
        id: &str,
        profile: &ConnectionProfile,
        databases: Vec<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Until the sizes arrive, the names show with empty numbers.
        let infos = self.database_infos.get(id).cloned();
        let loaded = infos.is_some();
        let mut rows: Vec<mongo::DatabaseInfo> = infos.unwrap_or_else(|| {
            databases
                .into_iter()
                .map(|name| mongo::DatabaseInfo {
                    name,
                    ..Default::default()
                })
                .collect()
        });
        let (column, ascending) = self.database_sort;
        rows.sort_by(|a, b| {
            let order = match column {
                DatabaseColumn::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                DatabaseColumn::Storage => a.storage_size.cmp(&b.storage_size),
                DatabaseColumn::Collections => a.collections.cmp(&b.collections),
                DatabaseColumn::Indexes => a.indexes.cmp(&b.indexes),
            };
            if ascending { order } else { order.reverse() }
        });
        let count = rows.len();
        let header = |label: &'static str, which: DatabaseColumn, cx: &mut Context<Self>| {
            let active = column == which;
            div()
                .id(gpui::SharedString::from(format!(
                    "mongster-db-sort-{label}"
                )))
                .flex()
                .items_center()
                .gap(px(4.))
                .cursor_pointer()
                .text_color(content(if active { 0.85 } else { 0.5 }))
                .hover(|s| s.text_color(content(0.9)))
                .child(label)
                .when(active, |d| {
                    d.child(
                        icon(
                            if ascending {
                                "chevron-up"
                            } else {
                                "chevron-down"
                            },
                            11.,
                        )
                        .text_color(content(0.6)),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (current, ascending) = this.database_sort;
                    this.database_sort = if current == which {
                        (which, !ascending)
                    } else {
                        // Names read A to Z; sizes and counts biggest first.
                        (which, which == DatabaseColumn::Name)
                    };
                    cx.notify();
                }))
        };
        // Until the sizes arrive, the numbers show as an ellipsis.
        let number = |text: String| if loaded { text } else { "…".to_owned() };
        let (create_id, refresh_id) = (id.to_owned(), id.to_owned());
        let columns = |name: AnyElement,
                       storage: AnyElement,
                       collections: AnyElement,
                       indexes: AnyElement| {
            div()
                .flex()
                .items_center()
                .child(div().flex_1().min_w_0().child(name))
                .child(div().w(px(140.)).child(storage))
                .child(div().w(px(110.)).child(collections))
                .child(div().w(px(90.)).child(indexes))
        };
        let table_header = columns(
            header("Database name", DatabaseColumn::Name, cx).into_any_element(),
            header("Storage size", DatabaseColumn::Storage, cx).into_any_element(),
            header("Collections", DatabaseColumn::Collections, cx).into_any_element(),
            header("Indexes", DatabaseColumn::Indexes, cx).into_any_element(),
        )
        .h(px(32.))
        .px(px(12.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .border_b_1()
        .border_color(content(0.08));
        let body = rows.into_iter().enumerate().map(|(index, info)| {
            let (open_id, open_name) = (id.to_owned(), info.name.clone());
            columns(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("db-database", 13.).text_color(content(0.5)))
                    .child(div().truncate().child(info.name.clone()))
                    .into_any_element(),
                div()
                    .font_family(crate::fonts::mono())
                    .child(number(super::collection_view::bytes(info.storage_size)))
                    .into_any_element(),
                div()
                    .font_family(crate::fonts::mono())
                    .child(number(info.collections.to_string()))
                    .into_any_element(),
                div()
                    .font_family(crate::fonts::mono())
                    .child(number(info.indexes.to_string()))
                    .into_any_element(),
            )
            .id(gpui::SharedString::from(format!(
                "mongster-db-row-{id}-{}",
                info.name
            )))
            .h(px(34.))
            .px(px(12.))
            .text_size(px(13.))
            .text_color(content(0.85))
            .rounded_md()
            .cursor_pointer()
            .when(index % 2 == 1, |d| d.bg(content(0.025)))
            .hover(|s| s.bg(content(0.06)))
            // Opens the database in the rail, as a click on it there does.
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_connections.insert(open_id.clone());
                if !this
                    .open_databases
                    .contains(&(open_id.clone(), open_name.clone()))
                {
                    this.open_database(&open_id, &open_name, cx);
                }
            }))
        });
        div()
            .id("mongster-connection-page")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(24.))
            .py(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.4))
                            .child(format!("DATABASES ({count})")),
                    )
                    .child(
                        modal::ghost_button("mongster-db-refresh", "Refresh")
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.load_database_overview(&refresh_id, cx)
                            })),
                    )
                    .child(
                        modal::primary_button("mongster-db-create", "Create database")
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_database_dialog(
                                    create_id.clone(),
                                    NameKind::CreateDatabase,
                                    window,
                                    cx,
                                )
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(table_header)
                    .children(body)
                    .when(count == 0, |d| {
                        d.child(
                            div()
                                .px(px(12.))
                                .py(px(10.))
                                .text_size(px(13.))
                                .text_color(content(0.45))
                                .child("This server holds no databases yet."),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(content(0.3))
                    .child(profile.redacted()),
            )
            .into_any_element()
    }

    /// Closes a server: its client, what was read from it and the tabs of
    /// its collections. The saved connection stays.
    fn disconnect(&mut self, id: &str, cx: &mut Context<Self>) {
        self.clients.remove(id);
        self.servers.remove(id);
        self.connecting.remove(id);
        self.open_connections.remove(id);
        self.open_databases.retain(|(profile, _)| profile != id);
        self.collections.retain(|(profile, _), _| profile != id);
        self.open_collections
            .retain(|(profile, _, _)| profile != id);
        self.indexes.retain(|(profile, _, _), _| profile != id);
        self.open_functions.retain(|(profile, _)| profile != id);
        self.functions.retain(|(profile, _), _| profile != id);
        self.users.retain(|(profile, _), _| profile != id);
        self.database_infos.remove(id);
        self.retain_tabs(
            |tab| !matches!(tab, WorkspaceTab::Collection(profile, ..) if profile == id),
        );
        cx.global::<LiveState>().forget(id);
        cx.notify();
    }

    /// Disconnects a server and forgets its saved connection.
    fn remove_connection(&mut self, id: &str, cx: &mut Context<Self>) {
        self.disconnect(id, cx);
        // Its saved password goes with it.
        let secret = id.to_owned();
        cx.background_executor()
            .spawn(async move { secrets::delete(&secret) })
            .detach();
        self.retain_tabs(|tab| !matches!(tab, WorkspaceTab::Connection(profile) if profile == id));
        self.profiles.retain(|profile| profile.id != id);
        self.persist_profiles(cx);
        cx.notify();
    }

    /// Keeps the tabs `keep` accepts, in every pane, with each pane's active
    /// one still on screen. Their views go with the tabs.
    fn retain_tabs(&mut self, keep: impl Fn(&WorkspaceTab) -> bool) {
        for pane in &mut self.panes {
            let active = pane.active_tab().cloned();
            pane.tabs.retain(|tab| keep(tab));
            pane.active = active
                .and_then(|active| pane.tabs.iter().position(|tab| *tab == active))
                .unwrap_or(0);
        }
        self.prune_panes();
    }

    fn toggle_connection(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.open_connections.contains(id) {
            self.open_connections.remove(id);
        } else {
            self.open_connections.insert(id.to_owned());
            // A connection that has not been opened yet, or that failed,
            // opens here.
            if matches!(self.servers.get(id), None | Some(ServerState::Failed(_)))
                && let Some(profile) = self.profiles.iter().find(|p| p.id == id).cloned()
            {
                self.connect(profile, cx);
            }
        }
        cx.notify();
    }

    /// The line above the page: the path to what the tab shows, and the
    /// server's address and whether it is connected.
    fn pane_header(&mut self, pane: usize) -> AnyElement {
        let (id, path): (&String, Vec<String>) = match self.panes[pane].active_tab() {
            Some(WorkspaceTab::Connection(id)) => (id, Vec::new()),
            Some(WorkspaceTab::Collection(id, database, collection, _)) => {
                (id, vec![database.clone(), collection.clone()])
            }
            _ => return div().into_any_element(),
        };
        let profile = self.profiles.iter().find(|profile| &profile.id == id);
        let name = profile.map_or_else(|| "Connection".to_owned(), |p| p.label());
        let address = profile.map(|p| p.address()).unwrap_or_default();
        let (status, color): (&str, u32) = match self.servers.get(id) {
            Some(ServerState::Ready(_)) => ("Connected", 0x22C55E),
            Some(ServerState::Connecting) => ("Connecting…", 0xEAB308),
            Some(ServerState::Failed(_)) => ("Failed", 0xE06C75),
            None => ("Disconnected", 0x8B8B8B),
        };
        let mut crumbs = vec![name];
        crumbs.extend(path);
        let last = crumbs.len() - 1;
        // One line, the height the page's header always had: the path, then
        // the server's address and its state in the same quiet ink.
        div()
            .h(px(PANE_HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(24.))
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .text_size(px(13.))
            .children(crumbs.into_iter().enumerate().map(|(index, crumb)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .flex_shrink_0()
                    .when(index > 0, |d| {
                        d.child(icon("chevron-right", 11.).text_color(content(0.3)))
                    })
                    .child(
                        div()
                            .text_color(content(if index == last { 0.95 } else { 0.55 }))
                            .when(index == last, |d| d.font_weight(FontWeight::MEDIUM))
                            .child(crumb),
                    )
            }))
            .child(div().flex_1())
            .when(!address.is_empty(), |row| {
                row.child(
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.4))
                        .truncate()
                        .child(address),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .ml(px(6.))
                    .text_size(px(12.))
                    .text_color(content(0.5))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
                    .child(status),
            )
            .into_any_element()
    }

    /// The panes side by side, with a divider between each two that drags
    /// to share the width out again. One pane fills the room alone.
    fn workspace(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut row = div().flex_1().min_w_0().flex().on_drag_move(cx.listener(
            |this, event: &DragMoveEvent<DraggedDivider>, _, cx| {
                let index = event.drag(cx).0;
                this.resize_panes(index, event.event.position.x, event.bounds, cx);
            },
        ));
        for index in 0..self.panes.len() {
            if index > 0 {
                row = row.child(pane_divider(index - 1));
            }
            row = row.child(self.pane(index, window, cx));
        }
        row.into_any_element()
    }

    /// One pane: its tabs, the path to what its tab shows and the page. A
    /// press anywhere in it makes it the focused pane.
    fn pane(&mut self, index: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let id = self.panes[index].id;
        // Shares that add up to the number of panes, so rounding never
        // leaves the row short of filling.
        let total: f32 = self.panes.iter().map(|pane| pane.size).sum();
        let grow = self.panes[index].size / total * self.panes.len() as f32;
        let welcome_tab = matches!(
            self.panes[index].active_tab(),
            None | Some(WorkspaceTab::Welcome)
        );
        let tabs = self.title_tabs(index, window, cx);
        let pane_header = self.pane_header(index);
        let page = self.content(index, cx);
        div()
            .id(("mongster-pane", id))
            .relative()
            .flex_basis(px(0.))
            .flex_grow(grow)
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .capture_any_mouse_down(cx.listener(move |this, _, _, cx| {
                if this.focused != index {
                    this.focused = index;
                    cx.notify();
                }
            }))
            .child(tabs)
            .when(!welcome_tab, |pane| pane.child(pane_header))
            .child(page)
            // While a tab is dragged, each half of the page is a drop that
            // opens a pane on its side.
            .when(cx.has_active_drag(), |pane| {
                pane.child(
                    div()
                        .absolute()
                        .top(px(TOP_BAR_HEIGHT))
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .flex()
                        .child(self.drop_half(id, false, cx))
                        .child(self.drop_half(id, true, cx)),
                )
            })
            .into_any_element()
    }

    /// Half a pane's page as a drop for a dragged tab: washed in the accent,
    /// with a line along the edge the new pane will take.
    fn drop_half(&self, pane: u64, after: bool, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_1()
            .h_full()
            .drag_over::<DraggedTab>(move |half, _, _, _| {
                let half = half.bg(accent_color().opacity(0.15));
                if after {
                    half.border_r_2().border_color(accent_color())
                } else {
                    half.border_l_2().border_color(accent_color())
                }
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                this.split_tab(dragged.pane, &dragged.tab, pane, after, cx)
            }))
            .into_any_element()
    }

    /// The page behind a pane's active tab.
    /// A pane's view of a collection, made when first needed; none until
    /// its server is connected.
    fn collection_view(
        &mut self,
        pane: u64,
        profile: &str,
        database: &str,
        collection: &str,
        copy: u32,
        cx: &mut Context<Self>,
    ) -> Option<Entity<CollectionView>> {
        let key = (
            pane,
            profile.to_owned(),
            database.to_owned(),
            collection.to_owned(),
            copy,
        );
        if let Some(view) = self.views.get(&key) {
            return Some(view.clone());
        }
        let client = self.clients.get(profile).cloned()?;
        let (database, collection) = (database.to_owned(), collection.to_owned());
        let view = cx.new(|cx| CollectionView::new(client, database, collection, cx));
        cx.subscribe(&view, |this, view, event: &Retargeted, cx| {
            this.retarget_tab(&view, &event.collection, cx)
        })
        .detach();
        self.views.insert(key, view.clone());
        Some(view)
    }

    fn content(&mut self, pane: usize, cx: &mut Context<Self>) -> AnyElement {
        let pane_id = self.panes[pane].id;
        match self.panes[pane].active_tab().cloned().as_ref() {
            Some(WorkspaceTab::Welcome) => welcome(self.saved_connections(), cx),
            Some(WorkspaceTab::Connection(id)) => {
                let profile = self
                    .profiles
                    .iter()
                    .find(|profile| &profile.id == id)
                    .cloned();
                match profile {
                    Some(profile) => match self.servers.get(id).cloned() {
                        Some(ServerState::Ready(databases)) => {
                            let id = id.clone();
                            self.database_table(&id, &profile, databases, cx)
                        }
                        state => connection_page(&profile, state),
                    },
                    None => welcome(self.saved_connections(), cx),
                }
            }
            Some(WorkspaceTab::Collection(id, database, collection, copy)) => {
                // A collection opens on its documents once its server is.
                match self.collection_view(pane_id, id, database, collection, *copy, cx) {
                    Some(view) => view.into_any_element(),
                    None => collection_page(database, collection),
                }
            }
            Some(WorkspaceTab::MyQueries) => super::my_queries::page(
                super::collection_view::saved_queries(cx),
                &self.queries_filters,
                self.my_queries_note.clone(),
                cx,
            ),
            None => welcome(self.saved_connections(), cx),
        }
    }

    /// The button that folds the connections rail away and brings it back.
    /// The rail's navigation rows, each an icon and a label, the open page's
    /// row lifted.
    fn rail_navigation(&self, cx: &mut Context<Self>) -> AnyElement {
        let row = |id: &'static str, label: &'static str, glyph: &'static str, selected: bool| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .aria_selected(selected)
                .cursor_pointer()
                .h(px(32.))
                .px(px(8.))
                .rounded_md()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(if selected { 1. } else { 0.5 }))
                .when(selected, |d| d.bg(content(0.1)))
                .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
                .child(icon(glyph, 16.).text_color(content(if selected { 0.7 } else { 0.35 })))
                .child(div().flex_1().child(label))
        };
        div()
            .pl(px(6.))
            .pr(px(8.))
            .pt(px(2.))
            .pb(px(8.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(
                row(
                    "mongster-nav-new-connection",
                    "New connection",
                    "plus",
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_new_connection(cx))),
            )
            .child(
                row(
                    "mongster-nav-my-queries",
                    "My Queries",
                    "braces",
                    self.panes[self.focused].active_tab() == Some(&WorkspaceTab::MyQueries),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings_section = None;
                    this.my_queries_note = None;
                    this.open_tab(WorkspaceTab::MyQueries, cx);
                })),
            )
            .into_any_element()
    }

    /// Home: the welcome page, with Settings closed.
    fn home_button(&self, cx: &mut Context<Self>) -> AnyElement {
        icon_button("mongster-home", "Home", "home")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.go_home(cx)),
            )
            .into_any_element()
    }

    fn go_home(&mut self, cx: &mut Context<Self>) {
        self.settings_section = None;
        self.open_tab(WorkspaceTab::Welcome, cx);
    }

    fn rail_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let (label, glyph) = if self.rail_collapsed {
            ("Show connections", "sidebar-open")
        } else {
            ("Hide connections", "sidebar-close")
        };
        icon_button("mongster-rail-toggle", label, glyph)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.rail_collapsed = !this.rail_collapsed;
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// The view menu's rows: a switch for each part of the tree.
    fn view_menu_items(sidebar: settings::SidebarSettings) -> Vec<MenuItem> {
        let switch = |id: &'static str, label: &'static str, on: bool| -> MenuItem {
            MenuAction {
                checked: on,
                switch: true,
                keep_open: true,
                ..MenuAction::new(id, label)
            }
            .into()
        };
        vec![
            MenuItem::Header("Show in sidebar".into()),
            switch(
                "system-databases",
                "System databases",
                sidebar.system_databases,
            ),
            switch(
                "system-collections",
                "System collections",
                sidebar.system_collections,
            ),
            switch("indexes", "Indexes", sidebar.indexes),
            switch("functions", "Functions", sidebar.functions),
            switch("users", "Users", sidebar.users),
        ]
    }

    /// Opens the rail's view menu. It stays open while its switches change,
    /// so several parts can be hidden in one go.
    fn open_view_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = Self::view_menu_items(cx.global::<AppSettings>().sidebar);
        let menu = cx.new(|cx| Menu::new("Show in sidebar", items, window, cx));
        self._view_menu_events =
            Some(
                cx.subscribe_in(&menu, window, |this, menu, event: &MenuEvent, _, cx| {
                    let MenuEvent::Picked(id, _) = event else {
                        this.view_menu = None;
                        this._view_menu_events = None;
                        cx.notify();
                        return;
                    };
                    let id = id.to_string();
                    this.change_settings(
                        |settings| {
                            let sidebar = &mut settings.sidebar;
                            let part = match id.as_str() {
                                "system-databases" => &mut sidebar.system_databases,
                                "system-collections" => &mut sidebar.system_collections,
                                "indexes" => &mut sidebar.indexes,
                                "functions" => &mut sidebar.functions,
                                "users" => &mut sidebar.users,
                                _ => return,
                            };
                            *part = !*part;
                        },
                        cx,
                    );
                    let items = Self::view_menu_items(cx.global::<AppSettings>().sidebar);
                    menu.update(cx, |menu, cx| menu.set_items(items, cx));
                    cx.notify();
                }),
            );
        self.view_menu = Some((menu, position));
        cx.notify();
    }

    /// The workspace theme select's list: Default first, then the rest by
    /// name, the current one checked.
    pub(crate) fn open_theme_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = cx.global::<AppSettings>().workspace_theme.clone();
        let items: Vec<MenuItem> = settings::sorted_themes()
            .into_iter()
            .map(|(id, label)| {
                MenuAction {
                    checked: id == current,
                    ..MenuAction::new(id, label)
                }
                .into()
            })
            .collect();
        let menu = cx.new(|cx| Menu::new("Workspace theme", items, window, cx));
        self._theme_menu_events =
            Some(
                cx.subscribe_in(&menu, window, |this, _, event: &MenuEvent, _, cx| {
                    this.theme_menu = None;
                    this._theme_menu_events = None;
                    if let MenuEvent::Picked(id, _) = event {
                        let id = id.to_string();
                        this.change_settings(|settings| settings.workspace_theme = id, cx);
                    }
                    cx.notify();
                }),
            );
        self.theme_menu = Some((menu, position));
        cx.notify();
    }

    /// Opens Settings on a section, over
    /// the rail and the pane, until Back to app.
    pub(crate) fn open_settings(&mut self, section: Section, cx: &mut Context<Self>) {
        if section == Section::Import && self.settings_section != Some(Section::Import) {
            self.import_note = None;
            self.find_imports();
        }
        self.settings_section = Some(section);
        cx.notify();
    }

    /// Looks for supported saved connections.
    fn find_imports(&mut self) {
        self.import_found = [import::Source::Robo3t, import::Source::Compass]
            .into_iter()
            .map(|source| (source, import::find(source)))
            .collect();
    }

    /// Imports the connections a tool keeps on this computer.
    pub(crate) fn import_from(&mut self, source: import::Source, cx: &mut Context<Self>) {
        match import::import(source) {
            Ok(imported) => self.add_imported(source, imported, cx),
            Err(error) => self.import_note = Some(error),
        }
        cx.notify();
    }

    /// Imports the connections in a file the user picks.
    pub(crate) fn choose_import_file(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = prompt.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match import::import_file(&path) {
                    Ok((source, imported)) => {
                        // A Compass export left unencrypted holds its
                        // passwords in clear text; Mongster now keeps them
                        // in the keychain, so the file is only a risk.
                        let clear = source == import::Source::Compass
                            && imported
                                .profiles
                                .iter()
                                .any(|p| !p.auth.password.is_empty());
                        this.add_imported(source, imported, cx);
                        if clear && let Some(note) = &mut this.import_note {
                            note.push_str(&format!(
                                " {} holds these passwords in clear text: delete it once \
                                 you no longer need it.",
                                path.display()
                            ));
                        }
                    }
                    Err(error) => this.import_note = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Adds imported profiles to the rail, leaving out a login it already
    /// has. Each password goes to the secret store with its profile.
    fn add_imported(
        &mut self,
        source: import::Source,
        imported: import::Imported,
        cx: &mut Context<Self>,
    ) {
        let (mut added, mut present) = (0, 0);
        let mut saving = Vec::new();
        let skipped = imported.skipped;
        for (index, mut profile) in imported.profiles.into_iter().enumerate() {
            if self.profiles.iter().any(|existing| {
                existing.uri == profile.uri && existing.auth.username == profile.auth.username
            }) {
                present += 1;
                continue;
            }
            // Made in one go: the index keeps the ids, and so their
            // keychain entries, apart.
            profile.id = format!("{}{index:02x}", profiles::new_id());
            let has_password = !profile.auth.password.is_empty();
            let kept = self.keep_profile(profile, cx);
            if has_password {
                saving.push(kept);
            } else {
                kept.detach();
            }
            added += 1;
        }
        let plural = |n: usize| if n == 1 { "connection" } else { "connections" };
        let mut note = format!(
            "Imported {added} {} from {}.",
            plural(added),
            source.label()
        );
        if present > 0 {
            note.push_str(&format!(
                " {present} {} already here.",
                if present == 1 { "was" } else { "were" }
            ));
        }
        if !skipped.is_empty() {
            note.push_str(" Left out: ");
            note.push_str(&skipped.join("; "));
            note.push('.');
        }
        log::log(cx, Level::Info, note.clone());
        self.import_note = Some(note);
        if saving.is_empty() {
            return;
        }
        // The count of saved passwords comes once the keychain (or the
        // vault) has answered, so the note never claims one it refused.
        cx.spawn(async move |this, cx| {
            let total = saving.len();
            let mut kept = 0;
            for task in saving {
                if task.await {
                    kept += 1;
                }
            }
            let _ = this.update(cx, |this, cx| {
                let place = if vault::enabled() {
                    "the master password's vault"
                } else {
                    "the system's keychain"
                };
                let mut line = if kept == 1 {
                    format!(" 1 password saved in {place}.")
                } else {
                    format!(" {kept} passwords saved in {place}.")
                };
                if kept < total {
                    line.push_str(&format!(
                        " {} could not be saved and will be asked for on the first \
                         connect (see the log).",
                        total - kept
                    ));
                }
                if let Some(note) = &mut this.import_note {
                    note.push_str(&line);
                }
                log::log(cx, Level::Info, line.trim_start().to_owned());
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_section = None;
        cx.notify();
    }

    /// Settings' rail: the sections under an empty title bar.
    fn settings_rail(&mut self, section: Section, cx: &mut Context<Self>) -> AnyElement {
        div()
            .w(px(RAIL_WIDTH))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(shell_fill())
            .border_r_1()
            .border_color(content(0.07))
            // macOS draws the window buttons in the rail's corner: they get
            // a title bar's height. Elsewhere the sections start at the top.
            .map(|rail| {
                if cfg!(target_os = "macos") {
                    rail.child(div().h(px(TOP_BAR_HEIGHT)).flex_shrink_0())
                } else {
                    rail.pt(px(8.))
                }
            })
            .child(div().flex_1().min_h_0().child(settings::nav(section, cx)))
            .into_any_element()
    }

    /// Changes the settings, keeps them and lets every open collection
    /// follow.
    pub(crate) fn change_settings(
        &mut self,
        change: impl FnOnce(&mut AppSettings),
        cx: &mut Context<Self>,
    ) {
        let mut settings = cx.global::<AppSettings>().clone();
        change(&mut settings);
        if let Ok(store) = self.store.lock() {
            settings.save(&store);
        }
        settings.apply_dates();
        cx.set_global(settings);
        cx.notify();
    }

    /// The saved connections, each with whether it is connected.
    fn saved_connections(&self) -> Vec<(ConnectionProfile, bool)> {
        self.profiles
            .iter()
            .map(|profile| {
                let connected =
                    matches!(self.servers.get(&profile.id), Some(ServerState::Ready(_)));
                (profile.clone(), connected)
            })
            .collect()
    }
}

/// A row of the rail's tree, stepped in by `depth`. `expanded` draws the
/// disclosure chevron; a leaf gets the same space so labels line up.
fn tree_row(
    id: String,
    depth: usize,
    expanded: Option<bool>,
    selected: bool,
) -> gpui::Stateful<gpui::Div> {
    tree_row_with_caret(id, depth, expanded, selected, None)
}

/// What a click on a row's caret does, when it is not the row's own click.
type CaretClick = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut gpui::App)>;

/// A row of the rail's tree whose caret can do something else than the
/// row: a collection's opens its indexes, the row opens its documents.
fn tree_row_with_caret(
    id: String,
    depth: usize,
    expanded: Option<bool>,
    selected: bool,
    on_caret: Option<CaretClick>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .group("mongster-tree-row")
        .cursor_pointer()
        .h(px(30.))
        .flex_shrink_0()
        .rounded_md()
        .pl(px(6. + INDENT * depth as f32))
        .pr(px(6.))
        .flex()
        .items_center()
        .gap(px(CARET_GAP))
        .when(selected, |row| row.bg(picked_accent().opacity(0.14)))
        .when(!selected, |row| row.hover(|s| s.bg(content(0.05))))
        .child(
            div()
                .size(px(CARET))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .when_some(expanded, |d, open| {
                    d.child(
                        icon(if open { "caret-down" } else { "caret-right" }, 11.)
                            .text_color(content(0.38)),
                    )
                })
                .when_some(on_caret, |d, on_caret| {
                    d.rounded(px(3.))
                        .hover(|s| s.bg(content(0.1)))
                        .on_mouse_down(MouseButton::Left, on_caret)
                }),
        )
}

/// A tree glyph's ink: one muted tone, so labels lead; the picked accent
/// marks the open item.
fn tree_ink(selected: bool) -> Hsla {
    if selected {
        picked_accent()
    } else {
        content(0.4)
    }
}

/// A quiet line in the tree, such as "Loading indexes…".
/// The hairline between pane `index` and the next, with a wider grip over
/// it that drags to resize them.
fn pane_divider(index: usize) -> AnyElement {
    div()
        .w(px(1.))
        .flex_shrink_0()
        .relative()
        .bg(content(0.07))
        .child(
            div()
                .id(("mongster-pane-divider", index))
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(-3.))
                .w(px(7.))
                .cursor_col_resize()
                .on_drag(DraggedDivider(index), |divider, _, _, cx| {
                    cx.new(|_| divider.clone())
                }),
        )
        .into_any_element()
}

fn note_row(depth: usize, text: &'static str) -> AnyElement {
    div()
        .h(px(26.))
        .flex_shrink_0()
        .pl(px(6. + INDENT * depth as f32 + CARET + CARET_GAP))
        .flex()
        .items_center()
        .text_size(px(12.))
        .text_color(content(0.4))
        .child(text)
        .into_any_element()
}

/// A row's label: brighter and heavier when it is the page on screen.
/// A tree row's Load button: it reads the row's databases or collections
/// from the server again, so the user sees when the app queries it. While
/// they load it turns into a spinner, shown without hovering.
fn load_button(
    id: String,
    label: &'static str,
    loading: bool,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let button = div()
        .id(gpui::SharedString::from(id.clone()))
        .size(px(20.))
        .flex_shrink_0()
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .tooltip(label_tooltip(if loading { "Loading…" } else { label }));
    if loading {
        button
            .child(crate::pulse::looping(
                gpui::SharedString::from(format!("{id}-spinner")),
                std::time::Duration::from_secs(1),
                crate::pulse::Rate::Smooth,
                |delta| {
                    icon("refresh-cw", 12.)
                        .text_color(content(0.7))
                        .with_transformation(gpui::Transformation::rotate(gpui::percentage(delta)))
                },
            ))
            .into_any_element()
    } else {
        button
            .cursor_pointer()
            .opacity(0.)
            .group_hover("mongster-tree-row", |s| s.opacity(1.))
            .hover(|s| s.bg(content(0.12)))
            .on_mouse_down(MouseButton::Left, on_click)
            .child(icon("refresh-cw", 12.).text_color(content(0.5)))
            .into_any_element()
    }
}

fn row_label(text: String, alpha: f32, selected: bool) -> gpui::Div {
    div()
        .min_w_0()
        .flex_1()
        .truncate()
        .text_size(px(14.))
        .text_color(content(if selected { 0.98 } else { alpha }))
        .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
        .child(text)
}

/// The page a connection opens on: the server's databases, as cards.
fn connection_page(profile: &ConnectionProfile, state: Option<ServerState>) -> AnyElement {
    let mut body = div().flex().flex_col().gap(px(2.));
    match state {
        None | Some(ServerState::Connecting) => {
            body = body.child(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .text_size(px(13.))
                    .text_color(content(0.45))
                    .child("Connecting…"),
            );
        }
        Some(ServerState::Failed(error)) => {
            body = body.child(
                div()
                    .m(px(8.))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(0xE06C75).opacity(0.35))
                    .bg(rgb(0xE06C75).opacity(0.08))
                    .px(px(10.))
                    .py(px(8.))
                    .text_size(px(12.))
                    .text_color(rgb(0xE06C75))
                    .child(error.clone()),
            );
        }
        // An open server gets its databases table (`database_table`).
        Some(ServerState::Ready(_)) => {}
    }
    div()
        .id("mongster-connection-page")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(24.))
        .py(px(20.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.4))
                        .child("DATABASES"),
                )
                .child(body)
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.3))
                        .child(profile.redacted()),
                ),
        )
        .into_any_element()
}

/// The page a collection opens on. The query area and the results grid come
/// next; this is the frame around them.
fn collection_page(database: &str, collection: &str) -> AnyElement {
    let collection = collection.to_owned();
    div()
        .id("mongster-collection-page")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(24.))
        .py(px(20.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(20.))
                        .line_height(px(25.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(1.))
                        .child(collection.clone()),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(content(0.45))
                        .child(format!("{database}.{collection}")),
                ),
        )
        .into_any_element()
}

impl Render for AppShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        settings::apply_theme(cx);
        if let Some(section) = self.settings_section {
            let rail = self.settings_rail(section, cx);
            let current = cx.global::<AppSettings>().clone();
            let page = if section == Section::Import {
                settings::import_page(&self.import_found, self.import_note.as_deref(), cx)
            } else if section == Section::Security {
                let store = self.store.clone();
                self.security
                    .get_or_insert_with(|| cx.new(|cx| SecurityPanel::new(store, cx)))
                    .clone()
                    .into_any_element()
            } else if section == Section::About {
                settings::about(self.update_panel.clone().into_any_element())
            } else {
                settings::page(section, &current, window, cx)
            };
            let mut root = div()
                .size_full()
                .flex()
                .bg(background_base())
                // Text that sets no colour of its own, such as a field's, takes the
                // theme's ink.
                .text_color(content(1.))
                .child(rail)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            // Settings' title bar: only room to move the
                            // window and for the caption buttons.
                            div()
                                .h(px(TOP_BAR_HEIGHT))
                                .flex_shrink_0()
                                .flex()
                                .child(crate::chrome::titlebar_drag_area().flex_1())
                                .child(
                                    div()
                                        .w(px(crate::chrome::client_controls_width(window)))
                                        .flex_shrink_0(),
                                ),
                        )
                        .child(page),
                );
            if crate::chrome::client_controls_width(window) > 0. {
                root = root.child(crate::chrome::window_chrome::controls(
                    window,
                    |_, window, _| window.remove_window(),
                ));
            }
            if let Some((menu, position)) = &self.theme_menu {
                root = root.child(menu_popover(menu, Anchor::Point(*position), cx));
            }
            return root
                .child(self.update_notice.clone())
                .children(crate::chrome::window_chrome::resize_handles(window))
                .into_any_element();
        }
        let rail = self.rail(cx);
        let workspace = self.workspace(window, cx);
        let unlock = self.unlock.as_ref().map(|(dialog, _)| {
            // Clicking outside does nothing: Unlock, Not now or Forgot it.
            modal::window_overlay(
                window,
                modal::overlay("mongster-unlock", dialog.clone(), |_, _| {}),
            )
        });
        // Compass's layout: the rail runs the full height on the left, and
        // the panes share the room beside it.
        let mut root = div()
            .size_full()
            .flex()
            .bg(background_base())
            // Text that sets no colour of its own, such as a field's, takes the
            // theme's ink.
            .text_color(content(1.))
            // Any click or key counts as use for the idle lock.
            .capture_any_mouse_down(|_, _, _| vault::touch())
            .capture_key_down(|_, _, _| vault::touch())
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedRailEdge>, _, cx| {
                    let width = (event.event.position.x - event.bounds.left()).as_f32();
                    this.rail_width = width.clamp(RAIL_MIN_WIDTH, RAIL_MAX_WIDTH);
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|this, _: &DraggedRailEdge, _, _| {
                if let Ok(store) = this.store.lock() {
                    let _ =
                        store.save_setting(RAIL_WIDTH_KEY, &this.rail_width.round().to_string());
                }
            }))
            .when(!self.rail_collapsed, |root| root.child(rail))
            .child(workspace)
            .children(unlock);
        // Client-side decorations: the caption buttons and the resize edges.
        // Closing removes the window; the last one quits the app.
        if crate::chrome::client_controls_width(window) > 0. {
            root = root.child(crate::chrome::window_chrome::controls(
                window,
                |_, window, _| window.remove_window(),
            ));
        }
        root = root.children(crate::chrome::window_chrome::resize_handles(window));
        root = root.child(self.update_notice.clone());
        root = root.child(self.connecting_notices(cx));
        if let Some((menu, position, _)) = &self.rail_menu {
            root = root.child(menu_popover(menu, Anchor::Point(*position), cx));
        }
        if let Some((menu, position)) = &self.view_menu {
            root = root.child(menu_popover(menu, Anchor::Point(*position), cx));
        }
        if let Some((menu, position, _, _)) = &self.tab_menu {
            root = root.child(menu_popover(menu, Anchor::Point(*position), cx));
        }
        if let Some(id) = self.pending_password.take() {
            self.open_password_prompt(id, window, cx);
        }
        if let Some((dialog, _)) = self.password_prompt.clone() {
            let shell = cx.weak_entity();
            root = root.child(modal::window_overlay(
                window,
                modal::overlay("mongster-password", dialog, move |_, cx| {
                    if let Some(shell) = shell.upgrade() {
                        shell.update(cx, |this, cx| {
                            this.password_prompt = None;
                            this._password_events = None;
                            cx.notify();
                        });
                    }
                }),
            ));
        }
        if let Some((dialog, _)) = self.database_dialog.clone() {
            let shell = cx.weak_entity();
            root = root.child(modal::window_overlay(
                window,
                modal::overlay("mongster-database", dialog, move |_, cx| {
                    if let Some(shell) = shell.upgrade() {
                        shell.update(cx, |this, cx| this.close_database_dialog(cx));
                    }
                }),
            ));
        }
        if let Some((dialog, _, _)) = self.object_dialog.clone() {
            let shell = cx.weak_entity();
            root = root.child(modal::window_overlay(
                window,
                modal::overlay("mongster-object", dialog, move |_, cx| {
                    if let Some(shell) = shell.upgrade() {
                        shell.update(cx, |this, cx| this.close_object_dialog(cx));
                    }
                }),
            ));
        }
        if let Some(target) = &self.confirm {
            let (title, body, action) = match target {
                RailTarget::Index(_, database, collection, spec) => (
                    "Drop Index",
                    format!(
                        "Drop the index {} of {database}.{collection}? Queries that use it slow down until it is created again.",
                        spec.get_str("name").unwrap_or_default()
                    ),
                    "Drop",
                ),
                RailTarget::Database(_, database) => (
                    "Drop Database",
                    format!(
                        "Drop the database {database} with every collection, document and index in it? This cannot be undone."
                    ),
                    "Drop",
                ),
                RailTarget::Collection(_, database, collection) => (
                    "Drop Collection",
                    format!(
                        "Drop {database}.{collection} with its documents and indexes? This cannot be undone."
                    ),
                    "Drop",
                ),
                RailTarget::Connection(id) => (
                    "Remove Connection",
                    format!(
                        "Remove the connection {} from Mongster? The server and its data are not touched.",
                        self.profiles
                            .iter()
                            .find(|p| &p.id == id)
                            .map(|p| p.label())
                            .unwrap_or_default()
                    ),
                    "Remove",
                ),
                RailTarget::Function(_, database, name, _) => (
                    "Remove Function",
                    format!("Remove the function {name} from {database}.system.js?"),
                    "Remove",
                ),
                _ => ("", String::new(), ""),
            };
            let (cancel, confirm) = (cx.weak_entity(), cx.weak_entity());
            let on_cancel = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                if let Some(shell) = cancel.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.confirm = None;
                        cx.notify();
                    });
                }
            };
            let on_confirm = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                if let Some(shell) = confirm.upgrade() {
                    shell.update(cx, |this, cx| this.confirm_drop(cx));
                }
            };
            let card = match (typed_name(target), self.confirm_input.clone()) {
                (Some(name), Some(input)) => {
                    let ready = self.confirm_typed(cx);
                    typed_confirm_card(title, body, name, input, ready, on_cancel, on_confirm)
                }
                _ => confirm_card(title, body, action, on_cancel, on_confirm),
            };
            let shell = cx.weak_entity();
            root = root.child(modal::window_overlay(
                window,
                modal::overlay("mongster-confirm", card, move |_, cx| {
                    if let Some(shell) = shell.upgrade() {
                        shell.update(cx, |this, cx| {
                            this.confirm = None;
                            cx.notify();
                        });
                    }
                }),
            ));
        }
        if let Some(dialog) = self.dialog.clone() {
            let shell = cx.weak_entity();
            let overlay = modal::window_overlay(
                window,
                modal::overlay("mongster-connection", dialog, move |_, cx| {
                    if let Some(shell) = shell.upgrade() {
                        shell.update(cx, |this, cx| this.close_dialog(cx));
                    }
                }),
            );
            root = root.child(overlay);
        }
        root.into_any_element()
    }
}
