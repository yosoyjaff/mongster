//! A collection's documents: the query input, Mongster's pager and the
//! results, each shaped after the classic style or after Compass as Settings
//! choose.
//!
//! - The query is Mongster's shell line, `db.getCollection('…').find({})`, or
//!   Compass's filter bar. Both read the shell's syntax.
//! - The pager is always Mongster's: skip and limit beside two arrows, 50
//!   documents to start with.
//! - The results are the classic Tree, Table and JSON views, or Compass's List,
//!   JSON and Table views.
//!
//! The table has a right-aligned row number,
//! bold monospace headers, one line per cell that ends in an ellipsis, a
//! chip naming any type plain text would hide, a copy button on hover,
//! columns sorted from their header and widened by dragging its edge. All
//! of it paints with the theme's tokens and syntax colours.
use crate::input::{AlternateSubmitted, Input, Submitted};
use crate::theme::*;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FontWeight, HighlightStyle,
    Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Render, Role, SharedString,
    StyledText, Subscription, UniformListScrollHandle, Window, div, prelude::*, px, rgb,
    uniform_list,
};
use gpui::{FocusHandle, Focusable, KeyBinding, ScrollHandle, ScrollStrategy, actions};
use mongodb::bson::{Bson, Document};
use std::collections::HashSet;
use std::time::Duration;

use super::bson_view::{self, Ink, Node, ShellKind};
use super::completion::{self, SharedVocabulary};
use super::document_dialog::{DocumentDialog, DocumentEvent, Purpose, delete_card};
use super::find::{self, CloseFind, Find, FindPrevious};
use super::log::{self, Level};
use super::mongo;
use super::settings::{AppSettings, DefaultView, Style};
use super::welcome::{primary_button_busy, quiet_button};
use crate::modal;
use crate::popover::AnchorSlot;
use crate::popover::{Anchor, Menu, MenuAction, MenuEvent, MenuItem, menu_popover};
use std::rc::Rc;

const ROW_HEIGHT: f32 = 30.;
const TREE_ROW_HEIGHT: f32 = 24.;
const TEXT_LINE_HEIGHT: f32 = 18.;
const HEADER_HEIGHT: f32 = 32.;
const INDEX_WIDTH: f32 = 56.;
const MIN_COLUMN: f32 = 64.;
const MAX_COLUMN: f32 = 360.;
const TREE_KEY_WIDTH: f32 = 340.;
const TREE_TYPE_WIDTH: f32 = 120.;
const TREE_INDENT: f32 = 16.;
/// A monospace glyph at 12px, for sizing columns to what they hold.
const CHAR_WIDTH: f32 = 7.2;
/// Mongster's limit when a collection opens.
const DEFAULT_LIMIT: i64 = 50;
/// The most documents a page holds. Every document on screen is kept with
/// its table cells and its text, so a page of millions would take all the
/// memory there is; Export is the way to read them all.
const MAX_LIMIT: i64 = 1000;
/// Compass's page sizes; a collection opens on 25.
const COMPASS_PAGE_SIZES: [i64; 6] = [10, 20, 25, 50, 75, 100];
/// How many queries Compass's history keeps for a collection.
const HISTORY_LIMIT: usize = 20;
const ERROR: u32 = 0xE06C75;

actions!(mongster_results, [TreeView, TableView, TextView]);

/// F2, F3 and F4 switch the results to Tree, Table and JSON.
pub(crate) fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("f2", TreeView, Some(find::RESULTS_CONTEXT)),
        KeyBinding::new("f3", TableView, Some(find::RESULTS_CONTEXT)),
        KeyBinding::new("f4", TextView, Some(find::RESULTS_CONTEXT)),
    ]);
}

/// The view last picked in any collection, which the Custom default view
/// opens the next one on. Kept for this run of the app.
static LAST_MODE: std::sync::Mutex<Mode> = std::sync::Mutex::new(Mode::DEFAULT);

/// The three results views. Mongster calls them Tree, Table and JSON (the shell's own print);
/// Compass List, Table and JSON.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Tree,
    Table,
    Text,
}

impl Mode {
    /// Before any view is picked, Custom opens a collection on its table.
    const DEFAULT: Mode = Mode::Table;

    /// The view a collection opens on: Settings → Collections → Default view.
    fn initial(settings: &AppSettings) -> Mode {
        match settings.default_view {
            DefaultView::Custom => LAST_MODE.lock().map(|mode| *mode).unwrap_or(Mode::DEFAULT),
            DefaultView::Tree => Mode::Tree,
            DefaultView::Table => Mode::Table,
            DefaultView::Text => Mode::Text,
        }
    }

    /// The views a style offers, in its own order, with its own names.
    fn options(style: Style) -> [(Mode, &'static str, &'static str); 3] {
        match style {
            Style::Classic => [
                (Mode::Table, "Table", "list-bullet"),
                (Mode::Tree, "Tree", "folder-tree"),
                (Mode::Text, "JSON", "code"),
            ],
            Style::Compass => [
                (Mode::Tree, "List", "list-bullet"),
                (Mode::Text, "JSON", "code"),
                (Mode::Table, "Table", "app-window"),
            ],
        }
    }
}

/// What a table cell holds, which decides its ink and its chip.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// The document has no such field.
    Missing,
    Null,
    Bool,
    Number,
    Text,
    ObjectId,
    Date,
    Object,
    Array,
    Other,
}

#[derive(Clone)]
struct Cell {
    text: SharedString,
    kind: Kind,
}

struct Column {
    name: SharedString,
    width: f32,
}

/// The pages of a collection: Compass's tabs, or, in the classic shape, what
/// its right-click menu opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CollectionPage {
    Documents,
    Aggregations,
    Schema,
    Validation,
}

/// The shell line ran on another collection than the view's: the view
/// now shows `collection`, and its tab follows it.
pub(crate) struct Retargeted {
    pub collection: String,
}

impl EventEmitter<Retargeted> for CollectionView {}

pub(crate) struct CollectionView {
    /// The page on screen, and the others once opened.
    tab_page: CollectionPage,
    aggregations: Option<Entity<super::pages::AggregationsView>>,
    schema: Option<Entity<super::pages::SchemaView>>,
    validation: Option<Entity<super::pages::ValidationView>>,
    client: mongodb::Client,
    database: String,
    collection: String,
    /// Mongster's shell line.
    shell: Entity<Input>,
    /// Compass's filter.
    filter: Entity<Input>,
    skip_input: Entity<Input>,
    limit_input: Entity<Input>,
    _subscriptions: Vec<Subscription>,
    settings: AppSettings,
    mode: Mode,
    documents: Vec<Document>,
    columns: Vec<Column>,
    rows: Vec<Vec<Cell>>,
    /// The Tree and List views' open objects and arrays, by path.
    expanded: HashSet<String>,
    /// The Tree view's lines, rebuilt every frame from what is expanded.
    nodes: Vec<Node>,
    /// The Text view's lines.
    text_lines: Vec<SharedString>,
    total: u64,
    /// The skip and limit the shown page was read with.
    skip: u64,
    limit: i64,
    elapsed: Duration,
    /// The column a header click sorts by, and its direction (1 or -1).
    sort: Option<(SharedString, i32)>,
    selected: Option<usize>,
    /// The column being widened: its index, where the drag started and the
    /// width it had then.
    resizing: Option<(usize, f32, f32)>,
    loading: bool,
    error: Option<String>,
    /// Bumped on every load, so a slow answer never replaces a newer one.
    generation: u64,
    scroll: UniformListScrollHandle,
    /// The right-click menu: where it opened and what it acts on.
    menu: Option<(Entity<Menu>, Point<Pixels>, Target)>,
    _menu_events: Option<Subscription>,
    dialog: Option<Entity<DocumentDialog>>,
    _dialog_events: Option<Subscription>,
    /// The document waiting for Delete's confirmation, by row.
    confirm_delete: Option<usize>,
    /// What the completions draw on: collections and the fields on screen.
    vocabulary: SharedVocabulary,
    /// Compass's Options: Project, Sort, Collation, Index Hint, Max Time
    /// MS, Skip and Limit.
    options: CompassOptions,
    options_open: bool,
    /// Compass's pager: the page on screen and how many documents a page
    /// holds.
    page: u64,
    page_size: i64,
    /// The Queries panel (recent and favorite queries), the clock button it
    /// opens from, its tab, and the recent query being saved as a favorite
    /// with the field its name is typed in.
    queries_open: bool,
    history_anchor: AnchorSlot,
    queries_tab: QueriesTab,
    naming: Option<(usize, Entity<Input>, Subscription)>,
    /// Watches the query inputs' focus: Compass's fields start as `{}`, and
    /// the favorites drop down while the query box is focused. Made on the
    /// first render, which has the window.
    focus_hooks: Vec<Subscription>,
    query_focused: bool,
    /// The favorite under the pointer in that drop-down, previewed beside it.
    favorite_preview: Option<usize>,
    /// The last script's output, the error that stopped it and how long it
    /// took; and the switch that stops the one running.
    script_output: Option<(String, Option<String>, Duration)>,
    script_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Compass's Skip and Limit the shown page was read with.
    compass_shown: (u64, u64),
    /// The Export menu at the bottom right, and the button it opens from.
    export_menu: Option<(Entity<Menu>, Subscription)>,
    export_anchor: AnchorSlot,
    exporting: bool,
    /// A file read for Import, waiting for the person to confirm: its
    /// path and documents.
    import_pending: Option<(std::path::PathBuf, std::sync::Arc<Vec<Document>>)>,
    /// Whether the Logs panel is open over the footer.
    logs_open: bool,
    /// What the last write did, under the results for a few seconds, with
    /// the `_id` it wrote to copy, and a count so an older timer never clears a newer one.
    notice: Option<(SharedString, Option<SharedString>)>,
    notice_generation: u64,
    /// The collection's storage statistics, for the tooltip over the
    /// document count.
    stats: Option<mongo::CollectionStats>,
    /// Holds the keyboard when the results are clicked, so Ctrl+F reaches
    /// them.
    focus: FocusHandle,
    /// Ctrl+F's bar over the results while open, the documents that match
    /// it and which of them is current.
    find: Option<Entity<Input>>,
    find_documents: Vec<usize>,
    find_index: Option<usize>,
    _find_subscriptions: Vec<Subscription>,
    /// How each view scrolls to a match.
    tree_scroll: UniformListScrollHandle,
    text_scroll: UniformListScrollHandle,
    cards_scroll: ScrollHandle,
    logs_scroll: UniformListScrollHandle,
    /// How many lines the panel showed last, to follow new ones.
    logs_seen: usize,
    /// How the last export went: the file it wrote, or why it failed.
    export_status: Option<Result<(String, std::path::PathBuf), String>>,
}

/// Compass's query options, each a field of its own.
struct CompassOptions {
    project: Entity<Input>,
    sort: Entity<Input>,
    collation: Entity<Input>,
    hint: Entity<Input>,
    max_time: Entity<Input>,
    skip: Entity<Input>,
    limit: Entity<Input>,
}

impl CompassOptions {
    fn all(&self) -> [&Entity<Input>; 7] {
        [
            &self.project,
            &self.sort,
            &self.collation,
            &self.hint,
            &self.max_time,
            &self.skip,
            &self.limit,
        ]
    }
}

/// A query that ran, as the history keeps it: the shell line in the
/// Classic style, the filter with its Project and Sort in Compass's.
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct HistoryEntry {
    shell: String,
    filter: String,
    project: String,
    sort: String,
}

impl HistoryEntry {
    /// Whether the entry belongs to `style`'s query input.
    fn is_for(&self, style: Style) -> bool {
        (style == Style::Classic) == !self.shell.is_empty()
    }

    /// One line that says what the query is.
    fn label(&self) -> String {
        if !self.shell.is_empty() {
            return self.shell.replace(['\n', '\r'], " ");
        }
        let mut label = if self.filter.is_empty() {
            "{}".to_owned()
        } else {
            self.filter.replace(['\n', '\r'], " ")
        };
        if !self.project.is_empty() {
            label.push_str(&format!("  project {}", self.project));
        }
        if !self.sort.is_empty() {
            label.push_str(&format!("  sort {}", self.sort));
        }
        label
    }
}

/// A kept query's two buttons in the Queries panel: Run, and Edit, which
/// puts it in the query input without running it. Shown on hover.
fn run_and_fill(
    list: &'static str,
    index: usize,
    entry: HistoryEntry,
    cx: &Context<CollectionView>,
) -> impl IntoElement {
    let button = |id: String, glyph: &'static str, tip: &'static str| {
        div()
            .id(SharedString::from(id))
            .flex_shrink_0()
            .size(px(22.))
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .opacity(0.)
            .group_hover("mongster-query-item", |s| s.opacity(1.))
            .hover(|s| s.bg(content(0.1)))
            .tooltip(label_tooltip(tip))
            .child(icon(glyph, 13.).text_color(content(0.6)))
    };
    let run = entry.clone();
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .child(
            button(format!("mongster-{list}-run-{index}"), "play", "Run").on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.apply_query(run.clone(), cx);
                },
            )),
        )
        .child(
            button(
                format!("mongster-{list}-edit-{index}"),
                "pencil-edit",
                "Put in the query box",
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.fill_query(entry.clone(), cx);
                let input = match this.settings.query {
                    Style::Classic => this.shell.clone(),
                    Style::Compass => this.filter.clone(),
                };
                window.focus(&input.focus_handle(cx), cx);
            })),
        )
}

/// A query kept under a name in Favorites, and when (Unix seconds; 0 for
/// one kept before that was recorded).
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct FavoriteQuery {
    name: String,
    #[serde(flatten)]
    entry: HistoryEntry,
    #[serde(default)]
    saved_at: i64,
}

/// How long ago a Unix time was, as Compass words it.
pub(crate) fn ago(at: i64) -> String {
    if at <= 0 {
        return String::new();
    }
    let seconds = (chrono::Utc::now().timestamp() - at).max(0);
    let (count, unit) = match seconds {
        0..60 => return "just now".into(),
        60..3_600 => (seconds / 60, "minute"),
        3_600..86_400 => (seconds / 3_600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

/// The recent and favorite queries of each namespace, shared by every tab
/// and kept in mongster.db between launches.
#[derive(Default)]
struct QueryHistory {
    entries: std::collections::HashMap<String, Vec<HistoryEntry>>,
    favorites: std::collections::HashMap<String, Vec<FavoriteQuery>>,
    store: Option<std::sync::Arc<std::sync::Mutex<super::store::Store>>>,
}

impl gpui::Global for QueryHistory {}

impl QueryHistory {
    /// Writes both lists back to mongster.db.
    fn save(&self) {
        let Some(store) = &self.store else {
            return;
        };
        let Ok(store) = store.lock() else {
            return;
        };
        if let Ok(raw) = serde_json::to_string(&self.entries) {
            let _ = store.save_setting(HISTORY_KEY, &raw);
        }
        if let Ok(raw) = serde_json::to_string(&self.favorites) {
            let _ = store.save_setting(FAVORITES_KEY, &raw);
        }
    }
}

const HISTORY_KEY: &str = "mongster.queryHistory";
const FAVORITES_KEY: &str = "mongster.queryFavorites";

/// The two lists of the Queries panel.
#[derive(Clone, Copy, PartialEq)]
enum QueriesTab {
    Recents,
    Favorites,
}

/// A favorite query as My Queries lists it: where it runs, its name and
/// what it is.
#[derive(Clone)]
pub(crate) struct SavedQuery {
    pub database: String,
    pub collection: String,
    /// Its place in its namespace's favorites, to run or remove it.
    pub index: usize,
    pub name: String,
    pub label: String,
    /// Typed in the Classic shell line, or Compass's filter bar.
    pub classic: bool,
    pub saved_at: i64,
    entry: HistoryEntry,
}

/// Every favorite query, newest first.
pub(crate) fn saved_queries(cx: &gpui::App) -> Vec<SavedQuery> {
    let Some(history) = cx.try_global::<QueryHistory>() else {
        return Vec::new();
    };
    let mut all: Vec<SavedQuery> = history
        .favorites
        .iter()
        .flat_map(|(namespace, list)| {
            let (database, collection) = namespace.split_once('.').unwrap_or((namespace, ""));
            list.iter()
                .enumerate()
                .map(move |(index, favorite)| SavedQuery {
                    database: database.to_owned(),
                    collection: collection.to_owned(),
                    index,
                    name: favorite.name.clone(),
                    label: favorite.entry.label(),
                    classic: !favorite.entry.shell.is_empty(),
                    saved_at: favorite.saved_at,
                    entry: favorite.entry.clone(),
                })
        })
        .collect();
    all.sort_by(|a, b| b.saved_at.cmp(&a.saved_at).then(a.name.cmp(&b.name)));
    all
}

/// Removes a favorite query.
pub(crate) fn forget_saved(query: &SavedQuery, cx: &mut gpui::App) {
    let namespace = format!("{}.{}", query.database, query.collection);
    let history = cx.default_global::<QueryHistory>();
    if let Some(list) = history.favorites.get_mut(&namespace)
        && query.index < list.len()
    {
        list.remove(query.index);
    }
    history.save();
}

/// Reads the query history saved by earlier launches.
pub(crate) fn start_history(
    store: std::sync::Arc<std::sync::Mutex<super::store::Store>>,
    cx: &mut gpui::App,
) {
    let read = |key: &str| {
        store
            .lock()
            .ok()
            .and_then(|store| store.setting(key).ok().flatten())
    };
    let entries = read(HISTORY_KEY)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let favorites = read(FAVORITES_KEY)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    cx.set_global(QueryHistory {
        entries,
        favorites,
        store: Some(store),
    });
}

/// What a right-click landed on: a document, and the field inside it (none
/// for the document itself). No document is the empty space around them.
#[derive(Clone)]
struct Target {
    document: Option<usize>,
    path: Vec<String>,
}

impl Target {
    /// A Tree or List node's path, `3.address.city`: the row, then the field.
    fn from_node(path: &str) -> Option<Self> {
        let mut segments = path.split('.');
        let document = segments.next()?.parse().ok()?;
        Some(Self {
            document: Some(document),
            path: segments.map(str::to_owned).collect(),
        })
    }
}

impl CollectionView {
    pub(crate) fn new(
        client: mongodb::Client,
        database: String,
        collection: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let vocabulary: SharedVocabulary = Default::default();
        let completer = |shell: bool| -> crate::input::Completer {
            let vocabulary = vocabulary.clone();
            Rc::new(move |text: &str, at: usize| {
                completion::complete(&vocabulary.borrow(), text, at, shell)
            })
        };
        let shell = cx.new(|cx| {
            let mut input =
                Input::field("Query", "db.getCollection('…').find({})", content(0.35), cx);
            input.set_text(bson_view::default_shell_query(&collection), cx);
            input.set_completer(completer(true));
            input.set_highlighter(query_highlights);
            // Enter starts a new line; Ctrl+Enter (⌘+Enter on macOS) runs
            // it. Ctrl+Z and Ctrl+Shift+Z (or Ctrl+Y) undo and redo.
            input.set_multiline(8.);
            input.set_undoable();
            input
        });
        let filter = cx.new(|cx| {
            let mut input = Input::field(
                "Filter",
                "Type a query: { field: 'value' }",
                content(0.35),
                cx,
            );
            input.set_completer(completer(false));
            input.set_highlighter(query_highlights);
            // Enter starts a new line; Ctrl+Enter (⌘+Enter on macOS) runs
            // it. Ctrl+Z and Ctrl+Shift+Z (or Ctrl+Y) undo and redo.
            input.set_multiline(8.);
            input.set_undoable();
            input
        });
        let pager_field = |label: &'static str, value: String, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut input = Input::field(label, "0", content(0.35), cx);
                input.set_centered(true);
                input.set_font_size(12.);
                input.set_text(value, cx);
                input
            })
        };
        let skip_input = pager_field("Skip", "0".to_owned(), cx);
        let limit_input = pager_field("Limit", DEFAULT_LIMIT.to_string(), cx);
        let option_field = |label: &'static str,
                            placeholder: &'static str,
                            query: bool,
                            cx: &mut Context<Self>| {
            let completer = query.then(|| completer(false));
            cx.new(|cx| {
                let mut input = Input::field(label, placeholder, content(0.35), cx);
                input.set_font_size(12.);
                if let Some(completer) = completer {
                    input.set_completer(completer);
                    input.set_highlighter(query_highlights);
                }
                input.set_alternate_submit(true);
                input.set_undoable();
                input
            })
        };
        let options = CompassOptions {
            project: option_field("Project", "{ field: 0 }", true, cx),
            sort: option_field("Sort", "{ field: -1 }", true, cx),
            collation: option_field("Collation", "{ locale: 'simple' }", true, cx),
            hint: option_field("Index Hint", "{ field: -1 }", true, cx),
            max_time: option_field("Max Time MS", "60000", false, cx),
            skip: option_field("Skip", "0", false, cx),
            limit: option_field("Limit", "0", false, cx),
        };
        // The database's collections, for `db.` and `getCollection('`.
        {
            let client = client.clone();
            let database = database.clone();
            let vocabulary = vocabulary.clone();
            let task = cx
                .background_executor()
                .spawn(async move { mongo::collections(&client, &database) });
            cx.spawn(async move |_, _| {
                if let Ok(collections) = task.await {
                    vocabulary.borrow_mut().collections = collections;
                }
            })
            .detach();
        }
        // A random sample of the collection's documents, in the background,
        // so the completions offer every field the collection holds and not
        // only the ones on the page, the most common first.
        {
            let client = client.clone();
            let namespace = format!("{database}.{collection}");
            let (database, collection) = (database.clone(), collection.clone());
            let vocabulary = vocabulary.clone();
            let task = cx
                .background_executor()
                .spawn(async move { mongo::sample_fields(&client, &database, &collection) });
            cx.spawn(async move |_, cx| {
                let result = task.await;
                cx.update(|cx| match result {
                    Ok(fields) => {
                        log::log(
                            cx,
                            Level::Info,
                            format!(
                                "sample {namespace}: {} fields from up to {} documents",
                                fields.len(),
                                mongo::SAMPLE_SIZE
                            ),
                        );
                        vocabulary.borrow_mut().sampled = fields;
                    }
                    Err(error) => {
                        log::log(cx, Level::Error, format!("sample {namespace}: {error}"))
                    }
                });
            })
            .detach();
        }
        let mut subscriptions = Vec::new();
        // The shell line runs what it holds, a query or a script.
        subscriptions.push(cx.subscribe(&shell, |this, _, _: &Submitted, cx| this.run_query(cx)));
        subscriptions.push(cx.subscribe(&shell, |this, _, _: &AlternateSubmitted, cx| {
            this.run_query(cx)
        }));
        let mut inputs = vec![&filter, &skip_input, &limit_input];
        inputs.extend(options.all());
        // Running a query starts again from Compass's first page.
        for input in inputs {
            subscriptions.push(cx.subscribe(input, |this, _, _: &Submitted, cx| {
                this.page = 0;
                this.load(cx)
            }));
            subscriptions.push(cx.subscribe(input, |this, _, _: &AlternateSubmitted, cx| {
                this.page = 0;
                this.load(cx)
            }));
        }
        // Settings apply to every open collection at once.
        subscriptions.push(cx.observe_global::<AppSettings>(|this, cx| {
            let settings = cx.global::<AppSettings>().clone();
            let view_changed = settings.view != this.settings.view;
            // Custom keeps the view on screen; a fixed default switches to it.
            let default_changed = settings.default_view != this.settings.default_view
                && settings.default_view != DefaultView::Custom;
            let dates_changed = settings.dates != this.settings.dates;
            this.settings = settings;
            if view_changed || default_changed {
                this.mode = Mode::initial(&this.settings);
            }
            if view_changed {
                this.expanded.clear();
            }
            if dates_changed {
                this.rows = tabulate(&this.documents).1;
            }
            if view_changed || dates_changed {
                this.rebuild_text();
            }
            cx.notify();
        }));
        let settings = cx.try_global::<AppSettings>().cloned().unwrap_or_default();
        let mut view = Self {
            client,
            database,
            collection,
            shell,
            filter,
            skip_input,
            limit_input,
            _subscriptions: subscriptions,
            mode: Mode::initial(&settings),
            settings,
            documents: Vec::new(),
            columns: Vec::new(),
            rows: Vec::new(),
            expanded: HashSet::new(),
            nodes: Vec::new(),
            text_lines: Vec::new(),
            total: 0,
            skip: 0,
            limit: DEFAULT_LIMIT,
            elapsed: Duration::ZERO,
            sort: None,
            selected: None,
            resizing: None,
            loading: false,
            error: None,
            generation: 0,
            scroll: UniformListScrollHandle::new(),
            menu: None,
            _menu_events: None,
            dialog: None,
            _dialog_events: None,
            confirm_delete: None,
            vocabulary,
            options,
            options_open: false,
            page: 0,
            page_size: COMPASS_PAGE_SIZES[2],
            queries_open: false,
            history_anchor: AnchorSlot::default(),
            queries_tab: QueriesTab::Recents,
            naming: None,
            focus_hooks: Vec::new(),
            query_focused: false,
            favorite_preview: None,
            script_output: None,
            script_cancel: None,
            compass_shown: (0, 0),
            export_menu: None,
            export_anchor: AnchorSlot::default(),
            exporting: false,
            logs_open: false,
            notice: None,
            notice_generation: 0,
            stats: None,
            focus: cx.focus_handle(),
            find: None,
            find_documents: Vec::new(),
            find_index: None,
            _find_subscriptions: Vec::new(),
            tree_scroll: UniformListScrollHandle::new(),
            text_scroll: UniformListScrollHandle::new(),
            cards_scroll: ScrollHandle::new(),
            logs_scroll: UniformListScrollHandle::new(),
            logs_seen: 0,
            export_status: None,
            import_pending: None,
            tab_page: CollectionPage::Documents,
            aggregations: None,
            schema: None,
            validation: None,
        };
        view.load(cx);
        view.refresh_stats(cx);
        view
    }

    /// The skip and limit typed in the pager.
    fn pager(&self, cx: &Context<Self>) -> (u64, i64) {
        let skip = self.skip_input.read(cx).content.trim().parse().unwrap_or(0);
        let limit = self
            .limit_input
            .read(cx)
            .content
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|limit| *limit > 0)
            .unwrap_or(DEFAULT_LIMIT)
            .min(MAX_LIMIT);
        (skip, limit)
    }

    fn set_pager(&mut self, skip: u64, limit: i64, cx: &mut Context<Self>) {
        self.skip_input
            .update(cx, |input, cx| input.set_text(skip.to_string(), cx));
        self.limit_input
            .update(cx, |input, cx| input.set_text(limit.to_string(), cx));
    }

    /// The query in the input Settings chose: Mongster's shell line with its
    /// pager, or Compass's filter and Options on Compass's page.
    fn find_query(&mut self, cx: &mut Context<Self>) -> Result<mongo::FindQuery, String> {
        let header_sort = self.sort.as_ref().map(|(field, direction)| {
            let mut sort = Document::new();
            sort.insert(field.to_string(), *direction);
            sort
        });
        match self.settings.query {
            Style::Classic => {
                let (mut skip, mut limit) = self.pager(cx);
                let query = bson_view::parse_shell_query(&self.shell.read(cx).content)?;
                if query.kind == ShellKind::FindOne {
                    // findOne reads the first match, wherever the pager is.
                    skip = query.skip.unwrap_or(0);
                    limit = 1;
                } else if query.skip.is_some() || query.limit.is_some() {
                    // A skip or limit typed into the shell line moves the
                    // pager. `limit(0)`, no limit in the shell, still reads
                    // a page.
                    skip = query.skip.unwrap_or(skip);
                    limit = query.limit.filter(|limit| *limit > 0).unwrap_or(limit);
                    self.set_pager(skip, limit.min(MAX_LIMIT), cx);
                }
                if limit > MAX_LIMIT {
                    log::log(
                        cx,
                        Level::Info,
                        format!("limit {limit} is more than a page holds; reading {MAX_LIMIT}"),
                    );
                    limit = MAX_LIMIT;
                    self.set_pager(skip, limit, cx);
                }
                Ok(mongo::FindQuery {
                    filter: query.filter,
                    projection: query.projection,
                    // A header click wins over a sort typed into the query.
                    sort: header_sort.or(query.sort),
                    collation: query.collation,
                    hint: query.hint,
                    max_time_ms: query.max_time_ms,
                    skip,
                    limit,
                })
            }
            Style::Compass => {
                let text = |input: &Entity<Input>| input.read(cx).content.trim().to_owned();
                let object = |input: &Entity<Input>| -> Result<Option<Document>, String> {
                    let text = text(input);
                    if text.is_empty() {
                        Ok(None)
                    } else {
                        bson_view::parse_object(&text).map(Some)
                    }
                };
                let number = |input: &Entity<Input>, name: &str| -> Result<u64, String> {
                    let text = text(input);
                    if text.is_empty() {
                        Ok(0)
                    } else {
                        text.parse()
                            .map_err(|_| format!("{name} needs a whole number, not {text}"))
                    }
                };
                let filter = bson_view::parse_object(&text(&self.filter))?;
                let (base_skip, cap) = (
                    number(&self.options.skip, "Skip")?,
                    number(&self.options.limit, "Limit")?,
                );
                let max_time = number(&self.options.max_time, "Max Time MS")?;
                let size = self.page_size as u64;
                // Compass pages within Skip and Limit.
                let offset = self.page * size;
                let limit = if cap > 0 {
                    size.min(cap.saturating_sub(offset)).max(1)
                } else {
                    size
                };
                Ok(mongo::FindQuery {
                    filter,
                    projection: object(&self.options.project)?,
                    sort: header_sort.or(object(&self.options.sort)?),
                    collation: object(&self.options.collation)?,
                    // An index's keys, or its name.
                    hint: match text(&self.options.hint) {
                        hint if hint.is_empty() => None,
                        hint => match bson_view::parse_value(&hint)? {
                            hint @ (Bson::Document(_) | Bson::String(_)) => Some(hint),
                            _ => {
                                return Err("Index Hint needs an index's keys, like \
                                     { field: 1 }, or its name."
                                    .to_owned());
                            }
                        },
                    },
                    max_time_ms: (max_time > 0).then_some(max_time),
                    skip: base_skip + offset,
                    limit: limit as i64,
                })
            }
        }
    }

    /// Compass's Skip and Limit options, as numbers.
    fn compass_bounds(&self, cx: &App) -> (u64, u64) {
        let number = |input: &Entity<Input>| input.read(cx).content.trim().parse().unwrap_or(0);
        (number(&self.options.skip), number(&self.options.limit))
    }

    /// How many documents the query reaches: in Compass, what Skip and
    /// Limit leave of the matches.
    fn shown_total(&self) -> u64 {
        match self.settings.query {
            Style::Classic => self.total,
            Style::Compass => {
                let (skip, cap) = self.compass_shown;
                let left = self.total.saturating_sub(skip);
                if cap > 0 { left.min(cap) } else { left }
            }
        }
    }

    /// Ctrl+F over the results: opens the find bar, or focuses it.
    fn open_find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        let field = match &self.find {
            Some(field) => field.clone(),
            None => {
                let field = find::field(cx);
                self._find_subscriptions = vec![
                    cx.subscribe(&field, |this, _, _: &crate::input::Changed, cx| {
                        this.refresh_find(true, cx)
                    }),
                    cx.subscribe(&field, |this, _, _: &Submitted, cx| {
                        this.step_find(false, cx)
                    }),
                ];
                self.find = Some(field.clone());
                field
            }
        };
        window.focus(&field.focus_handle(cx), cx);
        cx.notify();
    }

    /// The documents on the page that hold the find bar's text, as the
    /// shell prints them; `jump` shows the first.
    fn refresh_find(&mut self, jump: bool, cx: &mut Context<Self>) {
        let Some(field) = &self.find else {
            return;
        };
        let query = field.read(cx).content.trim().to_owned();
        self.find_documents = if query.is_empty() {
            Vec::new()
        } else {
            self.documents
                .iter()
                .enumerate()
                .filter(|(_, document)| {
                    let text = bson_view::shell_value(&Bson::Document((*document).clone()));
                    !find::find_all(&text, &query).is_empty()
                })
                .map(|(index, _)| index)
                .collect()
        };
        self.find_index = (!self.find_documents.is_empty()).then_some(0);
        if jump && let Some(&document) = self.find_documents.first() {
            self.reveal(document);
        }
        cx.notify();
    }

    fn step_find(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let count = self.find_documents.len();
        let Some(index) = self.find_index.filter(|_| count > 0) else {
            return;
        };
        let index = if backwards {
            (index + count - 1) % count
        } else {
            (index + 1) % count
        };
        self.find_index = Some(index);
        self.reveal(self.find_documents[index]);
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_none() {
            cx.propagate();
            return;
        }
        self._find_subscriptions.clear();
        self.find_documents.clear();
        self.find_index = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Selects a document and scrolls whichever view is showing to it.
    fn reveal(&mut self, document: usize) {
        self.selected = Some(document);
        match (self.mode, self.settings.view) {
            (Mode::Table, _) => self.scroll.scroll_to_item(document, ScrollStrategy::Center),
            (Mode::Tree, Style::Classic) => {
                let path = document.to_string();
                if let Some(row) = self
                    .nodes
                    .iter()
                    .position(|node| node.depth == 0 && node.path == path)
                {
                    self.tree_scroll.scroll_to_item(row, ScrollStrategy::Center);
                }
            }
            (Mode::Text, Style::Classic) => {
                let comment = format!("/* {} */", self.skip + document as u64 + 1);
                if let Some(line) = self.text_lines.iter().position(|line| *line == comment) {
                    self.text_scroll.scroll_to_item(line, ScrollStrategy::Top);
                }
            }
            (_, Style::Compass) => self.cards_scroll.scroll_to_item(document),
        }
    }

    /// How a document stands to the find bar: 0 no match, 1 a match, 2 the
    /// current one.
    fn find_mark(&self, document: usize) -> u8 {
        if self
            .find_index
            .and_then(|index| self.find_documents.get(index))
            == Some(&document)
        {
            2
        } else if self.find_documents.contains(&document) {
            1
        } else {
            0
        }
    }

    /// What to run: Compass's find, or whatever the classic shell line asks
    /// for: a find, a count, a distinct or a pipeline.
    fn operation(&mut self, cx: &mut Context<Self>) -> Result<mongo::Operation, String> {
        if self.settings.query == Style::Classic {
            let shell = bson_view::parse_shell_query(&self.shell.read(cx).content)?;
            match shell.kind {
                ShellKind::Find | ShellKind::FindOne => {}
                ShellKind::Count => {
                    let mut query = self.find_query(cx)?;
                    // A count counts every match, unless the query itself
                    // skips or limits.
                    query.skip = shell.skip.unwrap_or(0);
                    query.limit = shell.limit.unwrap_or(0);
                    return Ok(mongo::Operation::Count(query));
                }
                ShellKind::Aggregate(pipeline) => {
                    let (skip, limit) = self.pager(cx);
                    return Ok(mongo::Operation::Aggregate {
                        pipeline,
                        max_time_ms: shell.max_time_ms,
                        skip,
                        limit,
                    });
                }
                ShellKind::Distinct(field) => {
                    let (skip, limit) = self.pager(cx);
                    return Ok(mongo::Operation::Distinct {
                        field,
                        filter: shell.filter,
                        skip,
                        limit,
                    });
                }
            }
        }
        self.find_query(cx).map(mongo::Operation::Find)
    }

    /// Explain and Export work on finds; Mongster's other operations say so.
    fn require_find(&self, what: &str, cx: &App) -> Result<(), String> {
        if self.settings.query == Style::Classic {
            let shell = bson_view::parse_shell_query(&self.shell.read(cx).content)?;
            if !matches!(shell.kind, ShellKind::Find | ShellKind::FindOne) {
                return Err(format!("{what} works with find queries."));
            }
        }
        Ok(())
    }

    /// Runs the query in the input Settings chose.
    /// Whether the Classic shell line holds a script rather than one query.
    fn is_script(&self, cx: &App) -> bool {
        self.settings.query == Style::Classic
            && !super::script::is_single_query(&self.shell.read(cx).content)
    }

    /// Runs what the query input holds: a script, or the query from its
    /// first page.
    fn run_query(&mut self, cx: &mut Context<Self>) {
        self.page = 0;
        if self.is_script(cx) {
            self.run_script(cx);
        } else {
            self.load(cx);
        }
    }

    /// Runs the shell line as a script. What it prints
    /// goes to the output, and its last value, when it holds documents, to
    /// the result views.
    fn run_script(&mut self, cx: &mut Context<Self>) {
        let script = self.shell.read(cx).content.to_string();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        if let Some(previous) = self.script_cancel.replace(cancel.clone()) {
            previous.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        self.error = None;
        let (client, database) = (self.client.clone(), self.database.clone());
        let entry = HistoryEntry {
            shell: script.trim().to_owned(),
            ..HistoryEntry::default()
        };
        let task = cx
            .background_executor()
            .spawn(async move { super::script::run(client, database, &script, cancel) });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                this.script_cancel = None;
                let namespace = this.namespace();
                match &outcome.error {
                    Some(error) => {
                        log::log(cx, Level::Error, format!("script {namespace}: {error}"))
                    }
                    None => log::log(
                        cx,
                        Level::Info,
                        format!(
                            "script {namespace} in {:.3} s",
                            outcome.elapsed.as_secs_f64()
                        ),
                    ),
                }
                if outcome.error.is_none() {
                    this.remember(entry.clone(), cx);
                }
                this.show_documents(outcome.documents.unwrap_or_default(), outcome.elapsed);
                this.script_output = Some((outcome.output, outcome.error, outcome.elapsed));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Stops the running script. The window is free at once; a server call
    /// it is waiting on ends on its own and its answer is dropped.
    fn stop_script(&mut self, cx: &mut Context<Self>) {
        let Some(cancel) = self.script_cancel.take() else {
            return;
        };
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        self.generation += 1;
        self.loading = false;
        let output = self
            .script_output
            .take()
            .map(|(output, _, _)| output)
            .unwrap_or_default();
        self.script_output = Some((
            output,
            Some("The script was stopped.".into()),
            Duration::ZERO,
        ));
        cx.notify();
    }

    /// Puts a script's documents in the result views, as one page.
    fn show_documents(&mut self, documents: Vec<Document>, elapsed: Duration) {
        let (names, rows) = tabulate(&documents);
        self.set_columns(names, &rows);
        self.rows = rows;
        self.total = documents.len() as u64;
        self.limit = documents.len().max(1) as i64;
        self.skip = 0;
        self.documents = documents;
        self.elapsed = elapsed;
        self.selected = None;
        self.expanded.clear();
        self.rebuild_text();
        let mut vocabulary = self.vocabulary.borrow_mut();
        vocabulary.fields = completion::field_paths(&self.documents);
        vocabulary.types = completion::field_types(&self.documents);
    }

    /// The last script's output over the results: what it printed, and
    /// the error that stopped it.
    fn script_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (output, error, elapsed) = self.script_output.as_ref()?;
        let copied = output.clone();
        // With no documents under it, the output takes the room they would.
        let alone = self.documents.is_empty() && !self.loading;
        // What the panel draws stays small however much was printed: the
        // first lines, each cut to a screenful; Copy takes it all.
        const LINES: usize = 2_000;
        const WIDTH: usize = 2_000;
        let mut lines: Vec<AnyElement> = output
            .lines()
            .take(LINES)
            .map(|line| {
                let mut text: String = line.replace('\t', "    ").chars().take(WIDTH).collect();
                if line.chars().count() > WIDTH {
                    text.push('…');
                }
                div()
                    .min_h(px(17.))
                    .whitespace_nowrap()
                    .child(text)
                    .into_any_element()
            })
            .collect();
        let total = output.lines().count();
        if total > LINES {
            lines.push(
                div()
                    .text_color(content(0.45))
                    .child(format!(
                        "… {} more lines; Copy takes them all.",
                        total - LINES
                    ))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .map(|d| {
                    if alone {
                        d.flex_1().min_h_0()
                    } else {
                        d.flex_shrink_0()
                    }
                })
                .rounded_lg()
                .border_1()
                .border_color(content(0.1))
                .bg(content(0.03))
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(30.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .border_b_1()
                        .border_color(content(0.06))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(content(0.75))
                                .child("Output"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(11.))
                                .text_color(content(0.45))
                                .child(format!("{:.3} s", elapsed.as_secs_f64())),
                        )
                        .child(quiet_button(
                            "mongster-script-copy",
                            "Copy",
                            cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    copied.clone(),
                                ))
                            }),
                        ))
                        .child(
                            div()
                                .id("mongster-script-close")
                                .size(px(22.))
                                .rounded(px(5.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(content(0.08)))
                                .child(icon("close", 12.).text_color(content(0.5)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.script_output = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .id("mongster-script-output")
                        .map(|d| {
                            if alone {
                                d.flex_1().min_h_0()
                            } else {
                                d.max_h(px(200.))
                            }
                        })
                        .overflow_y_scroll()
                        .px(px(10.))
                        .py(px(8.))
                        .font_family(crate::fonts::mono())
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(content(0.85))
                        .children(lines)
                        .when(output.is_empty() && error.is_none(), |d| {
                            d.child(
                                div()
                                    .text_color(content(0.45))
                                    .child("The script printed nothing."),
                            )
                        })
                        .children(
                            error
                                .clone()
                                .map(|error| div().text_color(rgb(ERROR)).child(error)),
                        ),
                )
                .into_any_element(),
        )
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        // A script runs only when asked to (Run, Ctrl+Enter, a picked query):
        // paging or sorting must never repeat its writes.
        if self.is_script(cx) {
            return;
        }
        self.follow_shell_collection(cx);
        self.script_output = None;
        let operation = match self.operation(cx) {
            Ok(operation) => operation,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let namespace = format!("{}.{}", self.database, self.collection);
        let shell = |value: Bson| bson_view::shell_value(&value).replace(['\n', '\r'], " ");
        let query = match &operation {
            mongo::Operation::Find(query) => query.clone(),
            mongo::Operation::Count(query) => {
                let described = format!(
                    "count {namespace} {}",
                    shell(Bson::Document(query.filter.clone()))
                );
                return self.run(operation, 0, 1, described, cx);
            }
            mongo::Operation::Aggregate {
                pipeline,
                skip,
                limit,
                ..
            } => {
                let stages = Bson::Array(pipeline.iter().cloned().map(Bson::Document).collect());
                let described = format!(
                    "aggregate {namespace} {} skip {skip} limit {limit}",
                    shell(stages)
                );
                let (skip, limit) = (*skip, *limit);
                return self.run(operation, skip, limit, described, cx);
            }
            mongo::Operation::Distinct {
                field,
                filter,
                skip,
                limit,
            } => {
                let described = format!(
                    "distinct {namespace} '{field}' {} skip {skip} limit {limit}",
                    shell(Bson::Document(filter.clone()))
                );
                let (skip, limit) = (*skip, *limit);
                return self.run(operation, skip, limit, described, cx);
            }
        };
        let (skip, limit) = (query.skip, query.limit);
        let described = format!(
            "find {}.{} {}{}{} skip {skip} limit {limit}",
            self.database,
            self.collection,
            bson_view::shell_value(&Bson::Document(query.filter.clone())),
            query
                .sort
                .as_ref()
                .map(|sort| format!(
                    " sort {}",
                    bson_view::shell_value(&Bson::Document(sort.clone()))
                ))
                .unwrap_or_default(),
            query
                .projection
                .as_ref()
                .map(|projection| format!(
                    " project {}",
                    bson_view::shell_value(&Bson::Document(projection.clone()))
                ))
                .unwrap_or_default(),
        )
        .replace(['\n', '\r'], " ");
        self.run(operation, skip, limit, described, cx);
    }

    /// As in Robo 3T, the shell line decides where it runs: when it names
    /// another collection than the view's, the view moves to that one and
    /// leaves the old collection's pages and statistics behind.
    fn follow_shell_collection(&mut self, cx: &mut Context<Self>) {
        if self.settings.query != Style::Classic {
            return;
        }
        let Some(collection) = bson_view::shell_collection(&self.shell.read(cx).content) else {
            return;
        };
        if collection == self.collection {
            return;
        }
        self.collection = collection.clone();
        self.sort = None;
        self.selected = None;
        self.expanded.clear();
        self.tab_page = CollectionPage::Documents;
        self.aggregations = None;
        self.schema = None;
        self.validation = None;
        self.stats = None;
        self.refresh_stats(cx);
        cx.emit(Retargeted { collection });
    }

    /// Sends `operation` to the server and shows the page it returns.
    fn run(
        &mut self,
        operation: mongo::Operation,
        skip: u64,
        limit: i64,
        described: String,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.compass_bounds(cx);
        let entry = Some(match self.settings.query {
            Style::Classic => HistoryEntry {
                shell: self.shell.read(cx).content.trim().to_owned(),
                ..HistoryEntry::default()
            },
            Style::Compass => HistoryEntry {
                filter: self.filter.read(cx).content.trim().to_owned(),
                project: self.options.project.read(cx).content.trim().to_owned(),
                sort: self.options.sort.read(cx).content.trim().to_owned(),
                ..HistoryEntry::default()
            },
        });
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        self.error = None;
        let client = self.client.clone();
        let database = self.database.clone();
        let collection = self.collection.clone();
        let task = cx.background_executor().spawn(async move {
            mongo::run(&client, &database, &collection, operation).map(|page| {
                let table = tabulate(&page.documents);
                (page, table)
            })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match &result {
                    Ok((page, _)) => log::log(
                        cx,
                        Level::Info,
                        format!(
                            "{described} → {} of {} in {:.3} s",
                            page.documents.len(),
                            page.total,
                            page.elapsed.as_secs_f64()
                        ),
                    ),
                    Err(error) => log::log(cx, Level::Error, format!("{described}: {error}")),
                }
                match result {
                    Ok((page, (names, rows))) => {
                        this.set_columns(names, &rows);
                        this.rows = rows;
                        this.documents = page.documents;
                        this.total = page.total;
                        this.elapsed = page.elapsed;
                        this.skip = skip;
                        this.limit = limit;
                        this.compass_shown = bounds;
                        this.selected = None;
                        this.expanded.clear();
                        this.rebuild_text();
                        {
                            let mut vocabulary = this.vocabulary.borrow_mut();
                            vocabulary.fields = completion::field_paths(&this.documents);
                            vocabulary.types = completion::field_types(&this.documents);
                        }
                        if this.find.is_some() {
                            this.refresh_find(true, cx);
                        }
                        if let Some(entry) = entry.clone() {
                            this.remember(entry, cx);
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The Text view's lines, in the shape the chosen style prints.
    fn rebuild_text(&mut self) {
        self.text_lines = match self.settings.view {
            Style::Classic => bson_view::shell_text(&self.documents, self.skip + 1)
                .into_iter()
                .map(SharedString::from)
                .collect(),
            // Compass's JSON view draws each document in its own card.
            Style::Compass => Vec::new(),
        };
    }

    /// Takes the new page's columns, keeping the width of any column the
    /// user already sized.
    fn set_columns(&mut self, names: Vec<String>, rows: &[Vec<Cell>]) {
        let columns = names
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                let width = self
                    .columns
                    .iter()
                    .find(|column| column.name.as_ref() == name)
                    .map(|column| column.width)
                    .unwrap_or_else(|| fit_width(&name, rows, index));
                Column {
                    name: name.into(),
                    width,
                }
            })
            .collect();
        self.columns = columns;
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        let query = bson_view::default_shell_query(&self.collection);
        self.shell.update(cx, |input, cx| input.set_text(query, cx));
        self.filter
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        for input in self.options.all() {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
        self.sort = None;
        self.page = 0;
        self.set_pager(0, DEFAULT_LIMIT, cx);
        self.load(cx);
    }

    /// A header click: ascending, then descending, then the natural order.
    fn toggle_sort(&mut self, column: usize, cx: &mut Context<Self>) {
        let Some(name) = self.columns.get(column).map(|c| c.name.clone()) else {
            return;
        };
        self.sort = match &self.sort {
            Some((field, 1)) if *field == name => Some((name, -1)),
            Some((field, _)) if *field == name => None,
            _ => Some((name, 1)),
        };
        self.load(cx);
    }

    /// Mongster's arrows: the skip moves by one limit.
    fn page(&mut self, forward: bool, cx: &mut Context<Self>) {
        let (skip, limit) = self.pager(cx);
        let step = limit as u64;
        let skip = if forward {
            if skip + step >= self.total {
                return;
            }
            skip + step
        } else {
            if skip == 0 {
                return;
            }
            skip.saturating_sub(step)
        };
        self.set_pager(skip, limit, cx);
        self.load(cx);
    }

    fn toggle_expanded(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.expanded.remove(&path) {
            self.expanded.insert(path);
        }
        cx.notify();
    }

    /// The filters a right-click on a field offers, as the field's value
    /// allows: equal and not, the comparisons for numbers and dates, text
    /// search for strings, emptiness for arrays, and whether it exists.
    fn filter_items(&self, target: &Target, cx: &App) -> Vec<MenuItem> {
        let Some(document) = target.document.and_then(|row| self.documents.get(row)) else {
            return Vec::new();
        };
        let Some(value) =
            bson_view::value_at(document, &target.path).filter(|_| !target.path.is_empty())
        else {
            return Vec::new();
        };
        let path = bson_view::filter_path(&target.path);
        let shown = short(&bson_view::compact_shell(value), 28);
        // Each filter wears what it does: =, ≠, >, ≥, <, ≤, contains, …
        let action = |id: &'static str, label: String| -> MenuItem {
            let icon = match id {
                "filter:eq" => "filter-eq",
                "filter:ne" => "filter-ne",
                "filter:gt" => "filter-gt",
                "filter:gte" => "filter-gte",
                "filter:lt" => "filter-lt",
                "filter:lte" => "filter-lte",
                "filter:contains" => "filter-contains",
                "filter:starts" => "filter-starts",
                "filter:empty" => "filter-empty",
                "filter:nonempty" => "filter-nonempty",
                "filter:exists" => "check-circle",
                "filter:missing" => "circle-x",
                _ => "filter",
            };
            MenuAction::new(id, label).icon(icon).into()
        };
        let mut items = vec![
            MenuItem::Header(format!("Filter by {path}").into()),
            action("filter:eq", format!("equal to {shown}")),
            action("filter:ne", format!("not equal to {shown}")),
        ];
        if matches!(
            value,
            Bson::Double(_)
                | Bson::Int32(_)
                | Bson::Int64(_)
                | Bson::Decimal128(_)
                | Bson::DateTime(_)
                | Bson::Timestamp(_)
                | Bson::ObjectId(_)
        ) {
            items.push(action("filter:gt", format!("greater than {shown}")));
            items.push(action(
                "filter:gte",
                format!("greater than or equal to {shown}"),
            ));
            items.push(action("filter:lt", format!("less than {shown}")));
            items.push(action(
                "filter:lte",
                format!("less than or equal to {shown}"),
            ));
        }
        if let Bson::String(text) = value
            && !text.is_empty()
        {
            let text = short(text, 24);
            items.push(action("filter:contains", format!("contains “{text}”")));
            items.push(action("filter:starts", format!("starts with “{text}”")));
        }
        if matches!(value, Bson::Array(_)) {
            items.push(action("filter:empty", "is empty".to_owned()));
            items.push(action("filter:nonempty", "is not empty".to_owned()));
        }
        items.push(action("filter:exists", "exists".to_owned()));
        items.push(action("filter:missing", "does not exist".to_owned()));
        if self
            .current_filter(cx)
            .is_ok_and(|filter| !filter.is_empty())
        {
            items.push(
                MenuAction::new("filter:clear", "Clear filter")
                    .icon("x")
                    .into(),
            );
        }
        items
    }

    /// The filter of the query on screen: the find's in Mongster's shell line,
    /// Compass's filter field otherwise.
    fn current_filter(&self, cx: &App) -> Result<Document, String> {
        match self.settings.query {
            Style::Classic => {
                let query = bson_view::parse_shell_query(&self.shell.read(cx).content)?;
                Ok(match query.kind {
                    ShellKind::Find | ShellKind::FindOne => query.filter,
                    // A filter turns any other operation into a find.
                    _ => Document::new(),
                })
            }
            Style::Compass => bson_view::parse_object(&self.filter.read(cx).content),
        }
    }

    /// Adds a condition on the right-clicked field to the query's filter,
    /// writes it into the query and runs it. A comparison joins the ones
    /// already on the field, so `>` then `<` makes a range.
    fn apply_filter(&mut self, op: &str, target: &Target, cx: &mut Context<Self>) {
        let mut filter = match self.current_filter(cx) {
            Ok(filter) => filter,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        if op == "clear" {
            filter.clear();
        } else {
            let Some(value) = target
                .document
                .and_then(|row| self.documents.get(row))
                .and_then(|document| bson_view::value_at(document, &target.path))
                .cloned()
            else {
                return;
            };
            let path = bson_view::filter_path(&target.path);
            let text = match &value {
                Bson::String(text) => bson_view::literal_regex(text),
                _ => String::new(),
            };
            let regex = |pattern: String| {
                Bson::RegularExpression(mongodb::bson::Regex {
                    pattern,
                    options: "i".to_owned(),
                })
            };
            let operator = |name: &str, value: Bson| {
                let mut condition = Document::new();
                condition.insert(name, value);
                Bson::Document(condition)
            };
            let condition = match op {
                "eq" => value,
                "ne" => operator("$ne", value),
                "gt" => operator("$gt", value),
                "gte" => operator("$gte", value),
                "lt" => operator("$lt", value),
                "lte" => operator("$lte", value),
                "contains" => regex(text),
                "starts" => regex(format!("^{text}")),
                "exists" => operator("$exists", Bson::Boolean(true)),
                "missing" => operator("$exists", Bson::Boolean(false)),
                "empty" => operator("$size", Bson::Int32(0)),
                "nonempty" => {
                    let mut condition = Document::new();
                    condition.insert("$exists", true);
                    condition.insert("$ne", Bson::Array(Vec::new()));
                    Bson::Document(condition)
                }
                _ => return,
            };
            let operators = |document: &Document| {
                !document.is_empty() && document.keys().all(|key| key.starts_with('$'))
            };
            let condition = match (condition, filter.get(&path)) {
                (Bson::Document(new), Some(Bson::Document(old)))
                    if operators(&new) && operators(old) =>
                {
                    let mut merged = old.clone();
                    merged.extend(new);
                    Bson::Document(merged)
                }
                (condition, _) => condition,
            };
            filter.insert(path, condition);
        }
        let text = if filter.is_empty() {
            "{}".to_owned()
        } else {
            bson_view::compact_shell(&Bson::Document(filter))
        };
        match self.settings.query {
            Style::Classic => {
                let line =
                    bson_view::with_filter(&self.shell.read(cx).content, &text, &self.collection);
                self.shell.update(cx, |input, cx| input.set_text(line, cx));
            }
            Style::Compass => {
                let text = if text == "{}" { String::new() } else { text };
                self.filter.update(cx, |input, cx| input.set_text(text, cx));
            }
        }
        self.page = 0;
        self.load(cx);
    }

    /// Mongster's right-click menu over a document or one of its fields.
    fn open_menu(
        &mut self,
        target: Target,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_id = target
            .document
            .and_then(|row| self.documents.get(row))
            .is_some_and(|document| document.contains_key("_id"));
        let field = !target.path.is_empty();
        let filters = self.filter_items(&target, cx);
        let mut items: Vec<MenuItem> = if target.document.is_none() {
            // Off any document, only inserting makes sense.
            vec![
                MenuAction::new("insert", "Insert Document…")
                    .icon("plus")
                    .into(),
                MenuAction::new("insert-template", "Insert from Template…")
                    .icon("file-add")
                    .disabled(self.documents.is_empty())
                    .into(),
            ]
        } else {
            vec![
                MenuAction::new("edit", "Edit Document…")
                    .icon("pencil-edit")
                    .disabled(!has_id)
                    .into(),
                MenuAction::new("view", "View Document…").icon("eye").into(),
                MenuAction::new("insert", "Insert Document…")
                    .icon("plus")
                    .into(),
                MenuAction::new("insert-template", "Insert from Template…")
                    .icon("file-add")
                    .into(),
                MenuItem::Separator,
                MenuAction::new("copy-value", "Copy Value")
                    .icon("response-copy")
                    .into(),
                MenuAction::new("copy-name", "Copy Name")
                    .icon("response-copy")
                    .disabled(!field)
                    .into(),
                MenuAction::new("copy-path", "Copy Path")
                    .icon("response-copy")
                    .disabled(!field)
                    .into(),
                MenuItem::Separator,
                MenuAction::new("delete", "Delete Document…")
                    .icon("trash")
                    .disabled(!has_id)
                    .danger()
                    .into(),
            ]
        };
        // Filter by the field, above Delete.
        if !filters.is_empty() {
            let at = items.len().saturating_sub(2);
            items.splice(at..at, std::iter::once(MenuItem::Separator).chain(filters));
        }
        let menu = cx.new(|cx| Menu::new("Document", items, window, cx));
        self._menu_events =
            Some(
                cx.subscribe_in(&menu, window, |this, _, event: &MenuEvent, window, cx| {
                    let Some((_, _, target)) = this.menu.take() else {
                        return;
                    };
                    this._menu_events = None;
                    if let MenuEvent::Picked(id, _) = event {
                        this.run_menu(id, target, window, cx);
                    }
                    cx.notify();
                }),
            );
        self.menu = Some((menu, position, target));
        cx.notify();
    }

    fn run_menu(&mut self, id: &str, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(op) = id.strip_prefix("filter:") {
            return self.apply_filter(op, &target, cx);
        }
        match id {
            "insert" => return self.open_dialog(Purpose::Insert, None, window, cx),
            "insert-template" => return self.open_insert(window, cx),
            _ => {}
        }
        let Some(row) = target.document else {
            return;
        };
        let Some(document) = self.documents.get(row).cloned() else {
            return;
        };
        let value = || bson_view::value_at(&document, &target.path).cloned();
        match id {
            "edit" => {
                if let Some(id) = document.get("_id").cloned() {
                    self.open_dialog(Purpose::Edit(id), Some(&document), window, cx);
                }
            }
            "view" => self.open_dialog(Purpose::View, Some(&document), window, cx),
            "copy-value" => {
                let text = match value() {
                    Some(value) => bson_view::shell_value(&value),
                    None => bson_view::shell_value(&Bson::Document(document.clone())),
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            "copy-name" => {
                if let Some(name) = target.path.last() {
                    cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
                }
            }
            "copy-path" => {
                cx.write_to_clipboard(ClipboardItem::new_string(target.path.join(".")));
            }
            "delete" => {
                self.confirm_delete = Some(row);
                cx.notify();
            }
            _ => {}
        }
    }

    /// Insert from Template: Insert Document, starting from the fields of
    /// the loaded document that has the most, all blank and all required
    /// unless unchecked.
    fn open_insert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let template = bson_view::blank_template(&self.documents);
        self.open_dialog(
            Purpose::Insert,
            template.as_ref().map(|(template, _)| template),
            window,
            cx,
        );
        if let (Some(dialog), Some((_, required))) = (&self.dialog, template) {
            dialog.update(cx, |dialog, cx| dialog.set_required(required, cx));
        }
    }

    fn open_dialog(
        &mut self,
        purpose: Purpose,
        document: Option<&Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let namespace = format!("{}.{}", self.database, self.collection);
        let dialog = cx.new(|cx| DocumentDialog::new(purpose, namespace, document, window, cx));
        self._dialog_events = Some(cx.subscribe(
            &dialog,
            |this, dialog, event: &DocumentEvent, cx| match event {
                DocumentEvent::Save(id, document) => this.write(
                    mongo::Write::Replace(id.clone(), document.clone()),
                    Some(dialog),
                    cx,
                ),
                DocumentEvent::Insert(document) => {
                    this.write(mongo::Write::Insert(document.clone()), Some(dialog), cx)
                }
                DocumentEvent::Dismiss => this.close_dialog(cx),
            },
        ));
        self.dialog = Some(dialog);
        cx.notify();
    }

    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        self._dialog_events = None;
        cx.notify();
    }

    fn delete(&mut self, row: usize, cx: &mut Context<Self>) {
        self.confirm_delete = None;
        if let Some(id) = self
            .documents
            .get(row)
            .and_then(|document| document.get("_id"))
            .cloned()
        {
            self.write(mongo::Write::Delete(id), None, cx);
        }
        cx.notify();
    }

    /// Reads the collection's storage statistics again, in the background.
    fn refresh_stats(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let database = self.database.clone();
        let collection = self.collection.clone();
        let task = cx
            .background_executor()
            .spawn(async move { mongo::collection_stats(&client, &database, &collection) });
        cx.spawn(async move |this, cx| {
            // A view, or a user without the right, has no statistics; the
            // count shows without them.
            if let Ok(stats) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.stats = Some(stats);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Shows what a write did under the results, for a few seconds.
    fn show_notice(&mut self, done: &str, id: Option<String>, cx: &mut Context<Self>) {
        self.notice_generation += 1;
        let generation = self.notice_generation;
        self.notice = Some((done.to_owned().into(), id.map(Into::into)));
        // The newest news takes the place of an older export's.
        self.export_status = None;
        let timer = cx.background_executor().timer(Duration::from_secs(5));
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                if this.notice_generation == generation {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Sends a change to the server, then reads the page again. A failed
    /// save stays in its dialog with the server's error.
    fn write(
        &mut self,
        change: mongo::Write,
        dialog: Option<Entity<DocumentDialog>>,
        cx: &mut Context<Self>,
    ) {
        let namespace = format!("{}.{}", self.database, self.collection);
        let (done, known_id) = match &change {
            mongo::Write::Replace(id, _) => ("Document saved", Some(id.clone())),
            mongo::Write::Insert(_) => ("Document inserted", None),
            mongo::Write::Delete(id) => ("Document deleted", Some(id.clone())),
        };
        let described = match &change {
            mongo::Write::Replace(id, _) => {
                format!(
                    "replaceOne {namespace} {{ _id: {} }}",
                    bson_view::shell_value(id)
                )
            }
            mongo::Write::Insert(document) => format!(
                "insertOne {namespace} {}",
                bson_view::shell_value(&Bson::Document(document.clone()))
                    .replace(['\n', '\r'], " ")
            ),
            mongo::Write::Delete(id) => {
                format!(
                    "deleteOne {namespace} {{ _id: {} }}",
                    bson_view::shell_value(id)
                )
            }
        };
        let client = self.client.clone();
        let database = self.database.clone();
        let collection = self.collection.clone();
        let task = cx
            .background_executor()
            .spawn(async move { mongo::write(&client, &database, &collection, change) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |_, cx| match &result {
                Ok(Some(id)) => log::log(
                    cx,
                    Level::Info,
                    format!("{described} → _id {}", bson_view::shell_value(id)),
                ),
                Ok(None) => log::log(cx, Level::Info, described.clone()),
                Err(error) => log::log(cx, Level::Error, format!("{described}: {error}")),
            });
            let _ = this.update(cx, |this, cx| match result {
                Ok(id) => {
                    let id = id.or(known_id).map(|id| bson_view::shell_value(&id));
                    this.show_notice(done, id, cx);
                    this.refresh_stats(cx);
                    if dialog.is_some() {
                        this.close_dialog(cx);
                    }
                    this.load(cx);
                }
                Err(error) => match dialog {
                    Some(dialog) => dialog.update(cx, |dialog, cx| dialog.fail(error, cx)),
                    None => {
                        this.error = Some(error);
                        cx.notify();
                    }
                },
            });
        })
        .detach();
    }

    /// Mongster's query area: the shell line, with Reset and Run at its end.
    /// Where it runs is already in the breadcrumb above.
    fn classic_query(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_shrink_0()
            .rounded_lg()
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.04))
            .flex()
            .flex_col()
            .child(
                // Reset and Run stay by the first line while the query box
                // grows: 5 px around the 30 px buttons, 4 more around the
                // 22 px line.
                div()
                    .min_h(px(40.))
                    .py(px(5.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py(px(4.))
                            .font_family(crate::fonts::mono())
                            .child(self.shell.clone()),
                    )
                    .child(
                        // The Queries panel: recent and favorite queries.
                        div()
                            .relative()
                            .my(px(1.))
                            .child(self.history_anchor.probe())
                            .child(
                                div()
                                    .id("mongster-query-history")
                                    .size(px(28.))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .when(self.queries_open, |d| d.bg(content(0.08)))
                                    .hover(|s| s.bg(content(0.08)))
                                    .tooltip(label_tooltip("Queries"))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| this.toggle_queries(cx)),
                                    )
                                    .child(icon("clock", 14.).text_color(content(0.55))),
                            ),
                    )
                    .child(quiet_button(
                        "mongster-query-reset",
                        "Reset",
                        cx.listener(|this, _, _, cx| this.reset(cx)),
                    ))
                    .when(self.script_cancel.is_some(), |d| {
                        d.child(quiet_button(
                            "mongster-script-stop",
                            "Stop",
                            cx.listener(|this, _, _, cx| this.stop_script(cx)),
                        ))
                    })
                    .child(primary_button_busy(
                        "mongster-query-run",
                        "Run",
                        Some("play"),
                        self.loading,
                        cx.listener(|this, _, _, cx| this.run_query(cx)),
                    )),
            )
            .into_any_element()
    }

    /// Compass's query bar: the history clock, the filter, Explain, Reset,
    /// Find and Options, which opens Project, Sort, Collation, Index Hint,
    /// Max Time MS, Skip and Limit beneath.
    fn compass_query(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = |text: &'static str| {
            div()
                .w(px(84.))
                .flex_shrink_0()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(content(0.75))
                .child(text)
        };
        let field = |input: &Entity<Input>| {
            div()
                .flex_1()
                .min_w_0()
                .h(px(28.))
                .px(px(8.))
                .rounded_md()
                .border_1()
                .border_color(content(0.1))
                .bg(content(0.03))
                .flex()
                .items_center()
                .font_family(crate::fonts::mono())
                .child(input.clone())
        };
        let option_row = |name: &'static str, input: &Entity<Input>| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(label(name))
                .child(field(input))
        };
        div()
            .flex_shrink_0()
            .rounded_lg()
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.04))
            .flex()
            .flex_col()
            .child(
                // The buttons stay by the filter's first line while it grows.
                div()
                    .min_h(px(40.))
                    .py(px(5.))
                    .pl(px(4.))
                    .pr(px(4.))
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .child(
                        div()
                            .relative()
                            .my(px(1.))
                            .child(self.history_anchor.probe())
                            .child(
                                div()
                                    .id("mongster-query-history")
                                    .h(px(28.))
                                    .px(px(6.))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(content(0.08)))
                                    .tooltip(label_tooltip("Queries"))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| this.toggle_queries(cx)),
                                    )
                                    .child(icon("clock", 13.).text_color(content(0.55)))
                                    .child(icon("chevron-down", 10.).text_color(content(0.4))),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py(px(4.))
                            .font_family(crate::fonts::mono())
                            .child(self.filter.clone()),
                    )
                    .child(quiet_button(
                        "mongster-query-explain",
                        "Explain",
                        cx.listener(|this, _, window, cx| this.explain(window, cx)),
                    ))
                    .child(quiet_button(
                        "mongster-query-reset",
                        "Reset",
                        cx.listener(|this, _, _, cx| this.reset(cx)),
                    ))
                    .child(primary_button_busy(
                        "mongster-query-find",
                        "Find",
                        None,
                        self.loading,
                        cx.listener(|this, _, _, cx| {
                            this.page = 0;
                            this.load(cx);
                        }),
                    ))
                    .child(
                        div()
                            .id("mongster-query-options")
                            .my(px(1.))
                            .h(px(28.))
                            .px(px(8.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(picked_accent())
                            .hover(|s| s.bg(content(0.06)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.options_open = !this.options_open;
                                    cx.notify();
                                }),
                            )
                            .child("Options")
                            .child(
                                icon(
                                    if self.options_open {
                                        "chevron-down"
                                    } else {
                                        "chevron-right"
                                    },
                                    11.,
                                )
                                .text_color(picked_accent()),
                            ),
                    ),
            )
            .when(self.options_open, |bar| {
                bar.child(
                    div()
                        .px(px(12.))
                        .pt(px(4.))
                        .pb(px(12.))
                        .flex()
                        .gap(px(32.))
                        .border_t_1()
                        .border_color(content(0.06))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pt(px(8.))
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .child(option_row("Project", &self.options.project))
                                .child(option_row("Sort", &self.options.sort))
                                .child(option_row("Collation", &self.options.collation))
                                .child(option_row("Index Hint", &self.options.hint)),
                        )
                        .child(
                            div()
                                .w(px(380.))
                                .flex_shrink_0()
                                .pt(px(8.))
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .child(div().h(px(28.)))
                                .child(option_row("Max Time MS", &self.options.max_time))
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(12.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(content(0.75))
                                                        .child("Skip"),
                                                )
                                                .child(field(&self.options.skip)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(content(0.75))
                                                        .child("Limit"),
                                                )
                                                .child(field(&self.options.limit)),
                                        ),
                                ),
                        ),
                )
            })
            .into_any_element()
    }

    /// The pager of the chosen query input: Mongster's skip and limit between
    /// two arrows, or Compass's page size, range and arrows.
    fn pager_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        // While a query is out, the arrows of Refresh turn.
        let refresh = if self.loading {
            div()
                .id("mongster-refresh")
                .size(px(24.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .text_color(content(0.8))
                .tooltip(label_tooltip("Loading…"))
                .child(crate::pulse::looping(
                    "mongster-refresh-spinner",
                    Duration::from_secs(1),
                    crate::pulse::Rate::Smooth,
                    |delta| {
                        icon("refresh-cw", 14.)
                            .text_color(content(0.8))
                            .with_transformation(gpui::Transformation::rotate(gpui::percentage(
                                delta,
                            )))
                    },
                ))
        } else {
            icon_button("mongster-refresh", "Refresh", "refresh-cw").on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.load(cx)),
            )
        };
        match self.settings.query {
            Style::Classic => {
                let can_back = self.skip > 0;
                let can_forward = self.skip + (self.limit as u64) < self.total;
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        icon_button_enabled(
                            "mongster-page-back",
                            "Previous page",
                            "chevron-left",
                            can_back,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.page(false, cx)),
                        ),
                    )
                    .child(pager_field(self.skip_input.clone(), "Skip"))
                    .child(pager_field(self.limit_input.clone(), "Limit"))
                    .child(
                        icon_button_enabled(
                            "mongster-page-forward",
                            "Next page",
                            "chevron-right",
                            can_forward,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.page(true, cx)),
                        ),
                    )
                    .child(refresh)
                    .into_any_element()
            }
            Style::Compass => {
                let total = self.shown_total();
                let size = self.page_size as u64;
                let first = if self.documents.is_empty() {
                    0
                } else {
                    self.page * size + 1
                };
                let last = self.page * size + self.documents.len() as u64;
                let can_back = self.page > 0;
                let can_forward = last < total;
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .id("mongster-page-size")
                            .cursor_pointer()
                            .h(px(24.))
                            .px(px(8.))
                            .rounded_md()
                            .border_1()
                            .border_color(content(0.1))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(12.))
                            .text_color(content(0.7))
                            .hover(|s| s.bg(content(0.06)))
                            .tooltip(label_tooltip("Documents per page"))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.cycle_page_size(cx)),
                            )
                            .child(self.page_size.to_string())
                            .child(icon("chevrons-up-down", 11.).text_color(content(0.4))),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .text_size(px(12.))
                            .text_color(content(0.6))
                            .child(format!("{first} – {last} of {total}")),
                    )
                    .child(refresh)
                    .child(
                        icon_button_enabled(
                            "mongster-page-back",
                            "Previous page",
                            "chevron-left",
                            can_back,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.compass_page(false, cx)),
                        ),
                    )
                    .child(
                        icon_button_enabled(
                            "mongster-page-forward",
                            "Next page",
                            "chevron-right",
                            can_forward,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.compass_page(true, cx)),
                        ),
                    )
                    .into_any_element()
            }
        }
    }

    fn compass_page(&mut self, forward: bool, cx: &mut Context<Self>) {
        let size = self.page_size as u64;
        if forward {
            if (self.page + 1) * size >= self.shown_total() {
                return;
            }
            self.page += 1;
        } else {
            if self.page == 0 {
                return;
            }
            self.page -= 1;
        }
        self.load(cx);
    }

    fn cycle_page_size(&mut self, cx: &mut Context<Self>) {
        let next = COMPASS_PAGE_SIZES
            .iter()
            .position(|size| *size == self.page_size)
            .map_or(0, |index| (index + 1) % COMPASS_PAGE_SIZES.len());
        self.page_size = COMPASS_PAGE_SIZES[next];
        self.page = 0;
        self.load(cx);
    }

    /// Keeps a query that ran at the head of its history. The query every
    /// collection opens with (or an empty filter) is not worth keeping.
    fn remember(&mut self, entry: HistoryEntry, cx: &mut Context<Self>) {
        let plain = if entry.shell.is_empty() {
            entry.filter.is_empty() && entry.project.is_empty() && entry.sort.is_empty()
        } else {
            entry.shell == bson_view::default_shell_query(&self.collection)
        };
        if plain {
            return;
        }
        let namespace = self.namespace();
        let history = cx.default_global::<QueryHistory>();
        let list = history.entries.entry(namespace).or_default();
        list.retain(|known| *known != entry);
        list.insert(0, entry);
        list.truncate(HISTORY_LIMIT);
        history.save();
    }

    fn namespace(&self) -> String {
        format!("{}.{}", self.database, self.collection)
    }

    /// Watches the query inputs' focus, once. Compass's filter, Project,
    /// Sort and Collation take `{}` with the caret inside when entered
    /// empty; the filter and the shell line tell the favorites drop-down
    /// whether the query box is focused.
    fn hook_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_hooks.is_empty() {
            return;
        }
        let braced = [
            self.filter.clone(),
            self.options.project.clone(),
            self.options.sort.clone(),
            self.options.collation.clone(),
        ];
        for input in braced {
            let handle = input.focus_handle(cx);
            self.focus_hooks
                .push(cx.on_focus(&handle, window, move |_, _, cx| {
                    input.update(cx, |input, cx| {
                        if input.content.trim().is_empty() {
                            input.set_text("{}".into(), cx);
                            input.select_range(1..1, cx);
                        }
                    });
                }));
        }
        for input in [self.filter.clone(), self.shell.clone()] {
            let handle = input.focus_handle(cx);
            self.focus_hooks
                .push(cx.on_focus(&handle, window, |this, _, cx| {
                    this.query_focused = true;
                    cx.notify();
                }));
            self.focus_hooks
                .push(cx.on_blur(&handle, window, |this, _, cx| {
                    this.query_focused = false;
                    this.favorite_preview = None;
                    cx.notify();
                }));
        }
    }

    /// Compass's favorites under the query box: shown (when Settings keeps
    /// them on) while the box is focused and still holds the query it
    /// starts with, with the pointed one previewed beside the list.
    fn favorites_dropdown(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings.query_favorites || !self.query_focused || self.queries_open {
            return None;
        }
        let style = self.settings.query;
        let untouched = match style {
            Style::Classic => {
                self.shell.read(cx).content.trim()
                    == bson_view::default_shell_query(&self.collection)
            }
            Style::Compass => matches!(self.filter.read(cx).content.trim(), "" | "{}"),
        };
        if !untouched {
            return None;
        }
        let favorites: Vec<(usize, FavoriteQuery)> = cx
            .try_global::<QueryHistory>()
            .and_then(|history| history.favorites.get(&self.namespace()))
            .map(|list| {
                list.iter()
                    .cloned()
                    .enumerate()
                    .filter(|(_, favorite)| favorite.entry.is_for(style))
                    .collect()
            })
            .unwrap_or_default();
        if favorites.is_empty() {
            return None;
        }
        let preview = self
            .favorite_preview
            .and_then(|index| favorites.iter().find(|(i, _)| *i == index))
            .map(|(_, favorite)| favorite.entry.clone());
        let rows = favorites.into_iter().map(|(index, favorite)| {
            let pick = favorite.entry.clone();
            div()
                .id(("mongster-favorite-suggestion", index))
                .h(px(28.))
                .px(px(8.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .when(self.favorite_preview == Some(index), |d| {
                    d.bg(content(0.07))
                })
                .hover(|s| s.bg(content(0.07)))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.favorite_preview = Some(index);
                    } else if this.favorite_preview == Some(index) {
                        this.favorite_preview = None;
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.favorite_preview = None;
                        this.apply_query(pick.clone(), cx);
                    }),
                )
                .child(icon("star", 12.).text_color(content(0.55)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(crate::fonts::mono())
                        .text_size(px(12.))
                        .text_color(content(0.85))
                        .child(favorite.name.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(crate::fonts::mono())
                        .text_size(px(11.))
                        .text_color(content(0.45))
                        .child(ago(favorite.saved_at)),
                )
        });
        let card = || {
            div()
                .rounded(px(8.))
                .border_1()
                .border_color(content(0.1))
                .bg(floating_fill())
                .shadow(crate::popover::shadow())
        };
        let preview = preview.map(|entry| {
            let section = |title: &'static str, text: String| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.8))
                            .child(title),
                    )
                    .child(
                        div()
                            .font_family(crate::fonts::mono())
                            .text_size(px(12.))
                            .text_color(content(0.8))
                            .child(text),
                    )
            };
            let mut sections = Vec::new();
            if !entry.shell.is_empty() {
                sections.push(section("Query", entry.shell.clone()));
            } else {
                sections.push(section(
                    "Filter",
                    if entry.filter.is_empty() {
                        "{}".into()
                    } else {
                        entry.filter.clone()
                    },
                ));
                if !entry.project.is_empty() {
                    sections.push(section("Project", entry.project.clone()));
                }
                if !entry.sort.is_empty() {
                    sections.push(section("Sort", entry.sort.clone()));
                }
            }
            card()
                .w(px(260.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(sections)
        });
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .top(gpui::relative(1.))
                    // Under the typed text: past the clock in Compass's bar.
                    .left(px(if style == Style::Compass { 36. } else { 10. }))
                    .mt(px(2.))
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .child(
                        card()
                            .w(px(380.))
                            .p(px(4.))
                            .flex()
                            .flex_col()
                            .children(rows),
                    )
                    .children(preview),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// Opens or closes the Queries panel.
    fn toggle_queries(&mut self, cx: &mut Context<Self>) {
        self.queries_open = !self.queries_open;
        self.naming = None;
        cx.notify();
    }

    fn close_queries(&mut self, cx: &mut Context<Self>) {
        self.queries_open = false;
        self.naming = None;
        cx.notify();
    }

    /// Runs a query from My Queries.
    pub(crate) fn run_saved(&mut self, query: &SavedQuery, cx: &mut Context<Self>) {
        self.apply_query(query.entry.clone(), cx);
    }

    /// A kept query in the shape the query input on screen takes: a shell
    /// line's filter, projection and sort for Compass's bar, or the bar's
    /// for a shell line.
    fn converted(&self, entry: HistoryEntry) -> HistoryEntry {
        let text = |document: Option<Document>| {
            document
                .filter(|document| !document.is_empty())
                .map(|document| Bson::Document(document).into_relaxed_extjson().to_string())
                .unwrap_or_default()
        };
        match (self.settings.query, entry.shell.is_empty()) {
            (Style::Compass, false) => match bson_view::parse_shell_query(&entry.shell) {
                Ok(query) => HistoryEntry {
                    filter: text(Some(query.filter)),
                    project: text(query.projection),
                    sort: text(query.sort),
                    ..HistoryEntry::default()
                },
                Err(_) => entry,
            },
            (Style::Classic, true) => {
                let mut shell = format!(
                    "db.getCollection('{}').find({}",
                    self.collection.replace('\'', "\\'"),
                    if entry.filter.is_empty() {
                        "{}"
                    } else {
                        &entry.filter
                    }
                );
                if !entry.project.is_empty() {
                    shell.push_str(&format!(", {}", entry.project));
                }
                shell.push(')');
                if !entry.sort.is_empty() {
                    shell.push_str(&format!(".sort({})", entry.sort));
                }
                HistoryEntry {
                    shell,
                    ..HistoryEntry::default()
                }
            }
            _ => entry,
        }
    }

    /// Puts a kept query back in the query input and runs it.
    fn apply_query(&mut self, entry: HistoryEntry, cx: &mut Context<Self>) {
        self.fill_query(entry, cx);
        self.run_query(cx);
    }

    /// Puts a kept query in the query input without running it, to edit
    /// it first.
    fn fill_query(&mut self, entry: HistoryEntry, cx: &mut Context<Self>) {
        let entry = self.converted(entry);
        if entry.shell.is_empty() {
            self.filter
                .update(cx, |input, cx| input.set_text(entry.filter.clone(), cx));
            self.options
                .project
                .update(cx, |input, cx| input.set_text(entry.project.clone(), cx));
            self.options
                .sort
                .update(cx, |input, cx| input.set_text(entry.sort.clone(), cx));
            if !entry.project.is_empty() || !entry.sort.is_empty() {
                self.options_open = true;
            }
        } else {
            self.shell
                .update(cx, |input, cx| input.set_text(entry.shell.clone(), cx));
        }
        self.close_queries(cx);
    }

    /// Opens the name field under a recent query, to keep it in Favorites.
    fn start_naming(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| Input::field("Favorite name", "Name", content(0.35), cx));
        let events = cx.subscribe(&input, |this, _, _: &Submitted, cx| this.save_favorite(cx));
        window.focus(&input.focus_handle(cx), cx);
        self.naming = Some((index, input, events));
        cx.notify();
    }

    /// Keeps the recent query being named in Favorites, under its name
    /// (the query itself when no name was typed).
    fn save_favorite(&mut self, cx: &mut Context<Self>) {
        let Some((index, input, _)) = self.naming.take() else {
            return;
        };
        let namespace = self.namespace();
        let typed = input.read(cx).content.trim().to_owned();
        let history = cx.default_global::<QueryHistory>();
        let Some(entry) = history
            .entries
            .get(&namespace)
            .and_then(|list| list.get(index))
            .cloned()
        else {
            return;
        };
        let name = if typed.is_empty() {
            entry.label()
        } else {
            typed
        };
        let favorites = history.favorites.entry(namespace).or_default();
        favorites.retain(|known| known.entry != entry);
        favorites.insert(
            0,
            FavoriteQuery {
                name,
                entry,
                saved_at: chrono::Utc::now().timestamp(),
            },
        );
        history.save();
        self.queries_tab = QueriesTab::Favorites;
        cx.notify();
    }

    /// Forgets a recent query, or a favorite one.
    fn forget_query(&mut self, tab: QueriesTab, index: usize, cx: &mut Context<Self>) {
        let namespace = self.namespace();
        let history = cx.default_global::<QueryHistory>();
        match tab {
            QueriesTab::Recents => {
                if let Some(list) = history.entries.get_mut(&namespace)
                    && index < list.len()
                {
                    list.remove(index);
                }
            }
            QueriesTab::Favorites => {
                if let Some(list) = history.favorites.get_mut(&namespace)
                    && index < list.len()
                {
                    list.remove(index);
                }
            }
        }
        history.save();
        self.naming = None;
        cx.notify();
    }

    /// Compass's Queries panel under the clock: Recents and Favorites of
    /// this collection, for the query input on screen. Picking one puts it
    /// back and runs it.
    fn queries_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let namespace = self.namespace();
        let style = self.settings.query;
        let history = cx.try_global::<QueryHistory>();
        // Indices are each list's own, so a pick or a delete finds its entry.
        let recents: Vec<(usize, HistoryEntry)> = history
            .and_then(|history| history.entries.get(&namespace))
            .map(|list| {
                list.iter()
                    .cloned()
                    .enumerate()
                    .filter(|(_, entry)| entry.is_for(style))
                    .collect()
            })
            .unwrap_or_default();
        let favorites: Vec<(usize, FavoriteQuery)> = history
            .and_then(|history| history.favorites.get(&namespace))
            .map(|list| {
                list.iter()
                    .cloned()
                    .enumerate()
                    .filter(|(_, favorite)| favorite.entry.is_for(style))
                    .collect()
            })
            .unwrap_or_default();
        let tab = self.queries_tab;
        let segment =
            |id: &'static str, which: QueriesTab, glyph: &'static str, label: &'static str| {
                let on = tab == which;
                div()
                    .id(id)
                    .h(px(28.))
                    .px(px(12.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .map(|d| {
                        if on {
                            d.bg(content(0.9))
                                .text_color(background_base())
                                .font_weight(FontWeight::SEMIBOLD)
                        } else {
                            d.text_color(content(0.65)).hover(|s| s.bg(content(0.06)))
                        }
                    })
                    .child(icon(glyph, 12.).text_color(if on {
                        background_base()
                    } else {
                        content(0.55)
                    }))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.queries_tab = which;
                        this.naming = None;
                        cx.notify();
                    }))
            };
        let action = |id: SharedString, glyph: &'static str, tip: &'static str| {
            div()
                .id(id)
                .flex_shrink_0()
                .size(px(22.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .opacity(0.)
                .group_hover("mongster-query-item", |s| s.opacity(1.))
                .hover(|s| s.bg(content(0.1)))
                .tooltip(label_tooltip(tip))
                .child(icon(glyph, 13.).text_color(content(0.6)))
        };
        let query_text = |text: String| {
            div()
                .min_w_0()
                .truncate()
                .font_family(crate::fonts::mono())
                .text_size(px(12.))
                .text_color(content(0.8))
                .child(text)
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        match tab {
            QueriesTab::Recents => {
                for (index, entry) in recents {
                    let pick = entry.clone();
                    rows.push(
                        div()
                            .id(("mongster-recent-query", index))
                            .group("mongster-query-item")
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(content(0.05)))
                            .on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.apply_query(pick.clone(), cx)
                                }),
                            )
                            .child(query_text(entry.label()).flex_1())
                            .child(run_and_fill("recent", index, entry.clone(), cx))
                            .child(
                                action(
                                    format!("mongster-recent-favorite-{index}").into(),
                                    "star",
                                    "Save as favorite",
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.start_naming(index, window, cx);
                                    },
                                )),
                            )
                            .child(
                                action(
                                    format!("mongster-recent-delete-{index}").into(),
                                    "trash",
                                    "Remove from recents",
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.forget_query(QueriesTab::Recents, index, cx);
                                    },
                                )),
                            )
                            .into_any_element(),
                    );
                    if let Some((naming, input, _)) = &self.naming
                        && *naming == index
                    {
                        rows.push(
                            div()
                                .px(px(10.))
                                .pb(px(8.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(28.))
                                        .px(px(8.))
                                        .rounded_md()
                                        .border_1()
                                        .border_color(content(0.15))
                                        .bg(content(0.04))
                                        .flex()
                                        .items_center()
                                        .child(input.clone()),
                                )
                                .child(quiet_button(
                                    "mongster-favorite-cancel",
                                    "Cancel",
                                    cx.listener(|this, _, _, cx| {
                                        this.naming = None;
                                        cx.notify();
                                    }),
                                ))
                                .child(primary_button_busy(
                                    "mongster-favorite-save",
                                    "Save",
                                    None,
                                    false,
                                    cx.listener(|this, _, _, cx| this.save_favorite(cx)),
                                ))
                                .into_any_element(),
                        );
                    }
                }
            }
            QueriesTab::Favorites => {
                for (index, favorite) in favorites {
                    let pick = favorite.entry.clone();
                    rows.push(
                        div()
                            .id(("mongster-favorite-query", index))
                            .group("mongster-query-item")
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(content(0.05)))
                            .on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.apply_query(pick.clone(), cx)
                                }),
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
                                            .text_color(content(0.95))
                                            .child(favorite.name.clone()),
                                    )
                                    .child(query_text(favorite.entry.label())),
                            )
                            .child(run_and_fill("favorite", index, favorite.entry.clone(), cx))
                            .child(
                                action(
                                    format!("mongster-favorite-delete-{index}").into(),
                                    "trash",
                                    "Remove from favorites",
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.forget_query(QueriesTab::Favorites, index, cx);
                                    },
                                )),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        let body = if rows.is_empty() {
            div()
                .py(px(28.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .child(
                    icon(
                        if tab == QueriesTab::Recents {
                            "clock"
                        } else {
                            "star"
                        },
                        28.,
                    )
                    .text_color(content(0.3)),
                )
                .child(div().text_size(px(13.)).text_color(content(0.6)).child(
                    if tab == QueriesTab::Recents {
                        "Your recent queries will appear here."
                    } else {
                        "Your favorite queries will appear here."
                    },
                ))
                .into_any_element()
        } else {
            div()
                .id("mongster-queries-list")
                .max_h(px(320.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(rows)
                .into_any_element()
        };
        let view = cx.weak_entity();
        crate::popover::popover(
            "mongster-queries",
            Anchor::Slot(self.history_anchor.clone()),
        )
        .width(420.)
        .padding(16.)
        .on_dismiss(move |_, cx| {
            let _ = view.update(cx, |this, cx| this.close_queries(cx));
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(content(0.95))
                                .child("Queries in ")
                                .child(div().text_color(picked_accent()).child(namespace.clone())),
                        )
                        .child(
                            div()
                                .id("mongster-queries-close")
                                .flex_shrink_0()
                                .size(px(24.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(content(0.08)))
                                .child(icon("close", 13.).text_color(content(0.6)))
                                .on_click(cx.listener(|this, _, _, cx| this.close_queries(cx))),
                        ),
                )
                .child(
                    div().flex().child(
                        div()
                            .p(px(3.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(content(0.1))
                            .flex()
                            .gap(px(2.))
                            .child(segment(
                                "mongster-queries-recents",
                                QueriesTab::Recents,
                                "clock",
                                "Recents",
                            ))
                            .child(segment(
                                "mongster-queries-favorites",
                                QueriesTab::Favorites,
                                "star",
                                "Favorites",
                            )),
                    ),
                )
                .child(body),
        )
        .into_any_element()
    }

    /// Compass's Explain: the server's plan for the query, with its
    /// execution statistics, in a read-only document dialog.
    fn explain(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.require_find("Explain", cx) {
            self.error = Some(error);
            cx.notify();
            return;
        }
        let page = std::mem::take(&mut self.page);
        let query = self.find_query(cx);
        self.page = page;
        let query = match query {
            Ok(query) => query,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let client = self.client.clone();
        let database = self.database.clone();
        let collection = self.collection.clone();
        let task = cx
            .background_executor()
            .spawn(async move { mongo::explain(&client, &database, &collection, query) });
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = cx.update_window(window_handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| match result {
                    Ok(plan) => this.open_dialog(Purpose::Explain, Some(&plan), window, cx),
                    Err(error) => {
                        log::log(cx, Level::Error, format!("explain: {error}"));
                        this.error = Some(error);
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    /// Compass's Export menu: the query's results or the whole collection,
    /// as JSON or CSV.
    fn open_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<MenuItem> = vec![
            MenuItem::Header("Export query results".into()),
            MenuAction::new("query-json", "JSON…").icon("code").into(),
            MenuAction::new("query-csv", "CSV…")
                .icon("app-window")
                .into(),
            MenuItem::Separator,
            MenuItem::Header("Export the full collection".into()),
            MenuAction::new("all-json", "JSON…").icon("code").into(),
            MenuAction::new("all-csv", "CSV…").icon("app-window").into(),
        ];
        let menu = cx.new(|cx| Menu::new("Export", items, window, cx).width(240.));
        let events = cx.subscribe_in(&menu, window, |this, _, event: &MenuEvent, _, cx| {
            this.export_menu = None;
            if let MenuEvent::Picked(id, _) = event {
                let format = if id.ends_with("csv") {
                    mongo::ExportFormat::Csv
                } else {
                    mongo::ExportFormat::Json
                };
                this.export(id.starts_with("all"), format, cx);
            }
            cx.notify();
        });
        self.export_menu = Some((menu, events));
        cx.notify();
    }

    /// The query an export of the results runs: the one on screen, without
    /// the pager, but with a skip or limit the query itself sets.
    fn export_query(&mut self, cx: &mut Context<Self>) -> Result<mongo::FindQuery, String> {
        self.require_find("Export of the results", cx)?;
        let page = std::mem::take(&mut self.page);
        let query = self.find_query(cx);
        self.page = page;
        let mut query = query?;
        match self.settings.query {
            Style::Classic => {
                let shell = bson_view::parse_shell_query(&self.shell.read(cx).content)?;
                query.skip = shell.skip.unwrap_or(0);
                query.limit = shell.limit.unwrap_or(0);
            }
            Style::Compass => {
                let (skip, cap) = self.compass_bounds(cx);
                query.skip = skip;
                query.limit = cap as i64;
            }
        }
        Ok(query)
    }

    /// Asks where to save, then writes the documents there.
    fn export(&mut self, whole: bool, format: mongo::ExportFormat, cx: &mut Context<Self>) {
        let query = if whole {
            Ok(mongo::FindQuery::default())
        } else {
            self.export_query(cx)
        };
        let query = match query {
            Ok(query) => query,
            Err(error) => {
                self.export_status = Some(Err(error));
                cx.notify();
                return;
            }
        };
        let directory = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let name = format!(
            "{}.{}.{}",
            self.database,
            self.collection,
            format.extension()
        );
        let prompt = cx.prompt_for_new_path(&directory, Some(&name));
        let client = self.client.clone();
        let database = self.database.clone();
        let collection = self.collection.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = prompt.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.exporting = true;
                this.export_status = None;
                cx.notify();
            });
            let target = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    mongo::export(&client, &database, &collection, query, format, &target)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.exporting = false;
                match &result {
                    Ok(count) => log::log(
                        cx,
                        Level::Info,
                        format!("export {count} documents to {}", path.display()),
                    ),
                    Err(error) => log::log(cx, Level::Error, format!("export: {error}")),
                }
                this.export_status = Some(result.map(|count| {
                    let noun = if count == 1 { "document" } else { "documents" };
                    (
                        format!("Exported {count} {noun} to {}", path.display()),
                        path,
                    )
                }));
                cx.notify();
            });
        })
        .detach();
    }

    /// Compass's Import: a JSON or CSV file, read, then inserted once the
    /// person confirms how many documents it holds.
    fn choose_import(&mut self, cx: &mut Context<Self>) {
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
            let source = path.clone();
            let read = cx
                .background_executor()
                .spawn(async move { mongo::read_import(&source) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(documents) if documents.is_empty() => {
                        this.export_status =
                            Some(Err(format!("{} holds no documents.", path.display())));
                    }
                    Ok(documents) => {
                        this.import_pending = Some((path, std::sync::Arc::new(documents)))
                    }
                    Err(error) => this.export_status = Some(Err(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        let Some((path, documents)) = self.import_pending.take() else {
            return;
        };
        self.exporting = true;
        self.export_status = None;
        cx.notify();
        let client = self.client.clone();
        let (database, collection) = (self.database.clone(), self.collection.clone());
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let documents = std::sync::Arc::unwrap_or_clone(documents);
                    mongo::import(&client, &database, &collection, documents)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.exporting = false;
                match &result {
                    Ok(count) => log::log(
                        cx,
                        Level::Info,
                        format!("import {count} documents from {}", path.display()),
                    ),
                    Err(error) => log::log(cx, Level::Error, format!("import: {error}")),
                }
                this.export_status = Some(result.map(|count| {
                    let noun = if count == 1 { "document" } else { "documents" };
                    (
                        format!("Imported {count} {noun} from {}", path.display()),
                        path,
                    )
                }));
                this.load(cx);
                this.refresh_stats(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The line under the results: how the last export went on the left,
    /// Compass's Export on the right.
    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let status = if self.exporting {
            Some(
                div()
                    .text_color(content(0.5))
                    .child("Working…")
                    .into_any_element(),
            )
        } else {
            match &self.export_status {
                Some(Ok((message, path))) => {
                    let path = path.clone();
                    Some(
                        div()
                            .id("mongster-export-status")
                            .text_color(content(0.5))
                            .cursor_pointer()
                            .hover(|s| s.text_color(content(0.85)))
                            .tooltip(label_tooltip("Show in folder"))
                            .on_click(move |_, _, cx| cx.reveal_path(&path))
                            .child(message.clone())
                            .into_any_element(),
                    )
                }
                Some(Err(error)) => Some(
                    div()
                        .id("mongster-export-status")
                        .text_color(rgb(ERROR))
                        .child(error.clone())
                        .into_any_element(),
                ),
                None => self.notice.clone().map(|(done, id)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_color(content(0.5))
                        .child(icon("check", 11.).text_color(content(0.45)))
                        .child(done)
                        .when_some(id, |d, id| {
                            // Click the `_id` to copy it.
                            d.child(
                                div()
                                    .id("mongster-notice-id")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .px(px(4.))
                                    .rounded(px(4.))
                                    .font_family(crate::fonts::mono())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(content(0.06)).text_color(content(0.85)))
                                    .tooltip(label_tooltip("Copy _id"))
                                    .on_click({
                                        let id = id.clone();
                                        cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                id.to_string(),
                                            ));
                                            // Keep it up a little longer, now
                                            // that it was used.
                                            if let Some((done, id)) = this.notice.clone() {
                                                this.show_notice(
                                                    &done,
                                                    id.map(|id| id.to_string()),
                                                    cx,
                                                );
                                            }
                                        })
                                    })
                                    .child(id)
                                    .child(icon("response-copy", 10.).text_color(content(0.4))),
                            )
                        })
                        .into_any_element()
                }),
            }
        };
        // A small button of the footer's.
        let small = |id: &'static str, glyph: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .role(Role::Button)
                .h(px(18.))
                .px(px(6.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(11.))
                .cursor_pointer()
                .map(|d| {
                    if on {
                        d.bg(content(0.1)).text_color(content(1.))
                    } else {
                        d.text_color(content(0.55))
                            .hover(|s| s.bg(content(0.06)).text_color(content(1.)))
                    }
                })
                .child(icon(glyph, 11.).text_color(content(if on { 0.9 } else { 0.5 })))
                .child(label)
        };
        let errors = cx.try_global::<log::Log>().map_or(0, |log| {
            log.0.iter().filter(|e| e.level == Level::Error).count()
        });
        div()
            .h(px(18.))
            // Closer to the results than the page's usual gap.
            .mt(px(-6.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(11.))
                    .children(status),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        small("mongster-logs", "terminal", "Logs", self.logs_open)
                            .tooltip(label_tooltip("What ran against the server"))
                            .when(errors > 0, |d| {
                                d.child(div().text_color(rgb(ERROR)).child(errors.to_string()))
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.logs_open = !this.logs_open;
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        small("mongster-import", "cloud-upload", "Import", false).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.choose_import(cx)),
                        ),
                    )
                    .child(
                        div().relative().child(self.export_anchor.probe()).child(
                            small(
                                "mongster-export",
                                "download",
                                "Export",
                                self.export_menu.is_some(),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| this.open_export(window, cx)),
                            ),
                        ),
                    ),
            )
            .into_any_element()
    }

    /// Mongster's Logs panel: every tab's queries, writes and errors, the
    /// newest last.
    fn logs_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let entries: Vec<log::Entry> = cx
            .try_global::<log::Log>()
            .map(|log| log.0.iter().cloned().collect())
            .unwrap_or_default();
        let count = entries.len();
        // A new line scrolls the newest into view.
        if count != self.logs_seen && count > 0 {
            self.logs_scroll
                .scroll_to_item(count - 1, gpui::ScrollStrategy::Bottom);
        }
        self.logs_seen = count;
        div()
            .h(px(180.))
            .flex_shrink_0()
            .rounded_lg()
            .border_1()
            .border_color(content(0.08))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .h(px(26.))
                    .flex_shrink_0()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(content(0.06))
                    .text_size(px(11.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.7))
                            .child("Logs"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .child(
                                icon_button("mongster-logs-clear", "Clear", "trash").on_mouse_down(
                                    MouseButton::Left,
                                    |_, _, cx| {
                                        cx.default_global::<log::Log>().0.clear();
                                        cx.refresh_windows();
                                    },
                                ),
                            )
                            .child(
                                icon_button("mongster-logs-close", "Close", "x").on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.logs_open = false;
                                        cx.notify();
                                    }),
                                ),
                            ),
                    ),
            )
            .child(if count == 0 {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.))
                    .text_color(content(0.4))
                    .child("Nothing has run yet.")
                    .into_any_element()
            } else {
                uniform_list("mongster-logs-list", count, move |range, _, _| {
                    range
                        .map(|index| {
                            let entry = &entries[index];
                            div()
                                .h(px(18.))
                                .px(px(10.))
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .font_family(crate::fonts::mono())
                                .text_size(px(11.))
                                .whitespace_nowrap()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(content(0.35))
                                        .child(entry.time.clone()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .text_color(if entry.level == Level::Error {
                                            rgb(ERROR).into()
                                        } else {
                                            content(0.75)
                                        })
                                        .child(entry.message.clone()),
                                )
                        })
                        .collect()
                })
                .track_scroll(&self.logs_scroll)
                .flex_1()
                .into_any_element()
            })
            .into_any_element()
    }

    /// The line over the results: the collection, its count and the time
    /// the query took on the left; Mongster's pager and the views on the right.
    fn toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .h(px(32.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .text_color(content(0.5))
                    .child(icon("db-collection", 13.).text_color(content(0.5)))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.85))
                            .child(self.collection.clone()),
                    )
                    .child({
                        // The count in short ("2M docs"); the tooltip has
                        // the exact one and the collection's sizes.
                        let stats = self.stats;
                        let total = self.shown_total();
                        div()
                            .id("mongster-document-count")
                            .cursor_default()
                            .h(px(18.))
                            .px(px(6.))
                            .rounded(px(4.))
                            .bg(content(0.06))
                            .flex()
                            .items_center()
                            .text_size(px(11.))
                            .text_color(content(0.7))
                            .hover(|s| s.bg(content(0.1)))
                            .tooltip(move |_, cx| cx.new(|_| StatsTooltip(stats)).into())
                            .child(format!(
                                "{} {}",
                                compact_count(total),
                                if total == 1 { "doc" } else { "docs" }
                            ))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_color(content(0.35))
                            .child(icon("clock", 12.).text_color(content(0.35)))
                            .child(if self.loading {
                                "Loading…".to_owned()
                            } else {
                                format!("{:.3} sec.", self.elapsed.as_secs_f64())
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(self.pager_controls(cx))
                    .child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(content(0.1)))
                    .child(self.mode_switch(cx)),
            )
            .into_any_element()
    }

    /// The views the chosen style offers, as a segmented control.
    fn mode_switch(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("mongster-views")
            .role(Role::RadioGroup)
            .flex()
            .gap(px(2.))
            .rounded_md()
            .border_1()
            .border_color(content(0.1))
            .p(px(2.))
            .text_size(px(12.))
            .children(
                Mode::options(self.settings.view)
                    .into_iter()
                    .map(|(mode, label, glyph)| {
                        let selected = self.mode == mode;
                        div()
                            .id(SharedString::from(format!("mongster-view-{label}")))
                            .role(Role::RadioButton)
                            .aria_label(label)
                            .aria_selected(selected)
                            .h(px(20.))
                            .px(px(8.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .cursor_pointer()
                            .map(|d| {
                                if selected {
                                    d.bg(content(0.1)).text_color(content(1.))
                                } else {
                                    d.text_color(content(0.5))
                                        .hover(|s| s.text_color(content(1.)))
                                }
                            })
                            .child(icon(glyph, 12.).text_color(content(if selected {
                                0.9
                            } else {
                                0.45
                            })))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_mode(mode, cx)))
                    }),
            )
            .into_any_element()
    }

    /// Shows the results in another view, which Custom opens the next
    /// collection on.
    fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = mode;
        if let Ok(mut last) = LAST_MODE.lock() {
            *last = mode;
        }
        cx.notify();
    }

    /// The results in the chosen view, or what stands in for them.
    fn results(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(error) = &self.error {
            return div()
                .rounded_md()
                .border_1()
                .border_color(rgb(ERROR).opacity(0.35))
                .bg(rgb(ERROR).opacity(0.08))
                .px(px(12.))
                .py(px(10.))
                .text_size(px(12.))
                .text_color(rgb(ERROR))
                .child(error.clone())
                .into_any_element();
        }
        // A script that left no documents has said all it had in its output.
        if self.documents.is_empty() && self.script_output.is_some() && !self.loading {
            return div().into_any_element();
        }
        if self.documents.is_empty() {
            let unfiltered = match self.settings.query {
                Style::Classic => bson_view::parse_shell_query(&self.shell.read(cx).content)
                    .is_ok_and(|query| query.filter.is_empty()),
                Style::Compass => self.filter.read(cx).content.trim().is_empty(),
            };
            return empty_state(self.loading, self.total == 0 && unfiltered);
        }
        match (self.mode, self.settings.view) {
            (Mode::Table, _) => self.table(cx),
            (Mode::Tree, Style::Classic) => self.tree(cx),
            (Mode::Tree, Style::Compass) => self.list(cx),
            (Mode::Text, Style::Classic) => self.text(cx),
            (Mode::Text, Style::Compass) => self.json(cx),
        }
    }

    /// Mongster's Tree view: Key, Value and Type, one line per field, each
    /// document a root that opens into its fields.
    fn tree(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut nodes = Vec::new();
        for (index, document) in self.documents.iter().enumerate() {
            let path = index.to_string();
            let number = self.skip + index as u64 + 1;
            let key = match document.get("_id") {
                Some(id) => format!("({number}) {}", bson_view::summary(id, Style::Classic)),
                None => format!("({number})"),
            };
            let open = self.expanded.contains(&path);
            nodes.push(Node {
                depth: 0,
                path: path.clone(),
                key,
                value: bson_view::summary(&Bson::Document(document.clone()), Style::Classic),
                type_name: "Object",
                ink: Ink::Muted,
                expandable: !document.is_empty(),
                expanded: open,
            });
            if open {
                bson_view::flatten(
                    document,
                    &path,
                    1,
                    Style::Classic,
                    &self.expanded,
                    &mut nodes,
                );
            }
        }
        self.nodes = nodes;
        let entity = cx.entity();
        div()
            .flex_1()
            .min_h_0()
            .rounded_lg()
            .border_1()
            .border_color(content(0.08))
            .overflow_hidden()
            .flex()
            .flex_col()
            .font_family(crate::fonts::mono())
            .text_size(px(12.))
            .child(
                div()
                    .h(px(HEADER_HEIGHT))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .bg(content(0.03))
                    .border_b_1()
                    .border_color(content(0.08))
                    .font_weight(FontWeight::BOLD)
                    .text_color(content(0.75))
                    .child(div().w(px(TREE_KEY_WIDTH)).px(px(10.)).child("Key"))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .px(px(10.))
                            .border_l_1()
                            .border_color(content(0.05))
                            .child("Value"),
                    )
                    .child(
                        div()
                            .w(px(TREE_TYPE_WIDTH))
                            .h_full()
                            .flex()
                            .items_center()
                            .px(px(10.))
                            .border_l_1()
                            .border_color(content(0.05))
                            .child("Type"),
                    ),
            )
            .child(
                uniform_list("mongster-tree", self.nodes.len(), move |range, _, cx| {
                    entity.update(cx, |this, cx| {
                        range
                            .filter_map(|index| this.tree_row(index, cx))
                            .collect::<Vec<_>>()
                    })
                })
                .track_scroll(&self.tree_scroll)
                .flex_1()
                .min_h_0(),
            )
            .into_any_element()
    }

    fn tree_row(&self, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let node = self.nodes.get(index)?;
        let path = node.path.clone();
        let expandable = node.expandable;
        // A document's own row shows how it stands to Find.
        let mark = if node.depth == 0 {
            path.parse().map_or(0, |document| self.find_mark(document))
        } else {
            0
        };
        Some(
            div()
                .id(("mongster-tree-row", index))
                // A list row is only as wide as its content unless told,
                // which would pull Type in beside the value.
                .w_full()
                .h(px(TREE_ROW_HEIGHT))
                .flex()
                .items_center()
                .border_b_1()
                .border_color(content(0.04))
                // Mongster's alternating rows.
                .when(index % 2 == 1, |d| d.bg(content(0.02)))
                .map(|d| match mark {
                    2 => d.bg(accent_color().opacity(0.2)),
                    1 => d.bg(accent_color().opacity(0.08)),
                    _ => d,
                })
                .hover(|s| s.bg(content(0.05)))
                .on_mouse_down(MouseButton::Right, {
                    let path = path.clone();
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        if let Some(target) = Target::from_node(&path) {
                            cx.stop_propagation();
                            this.open_menu(target, event.position, window, cx);
                        }
                    })
                })
                .when(expandable, |d| {
                    d.cursor_pointer().on_click(
                        cx.listener(move |this, _, _, cx| this.toggle_expanded(path.clone(), cx)),
                    )
                })
                .child(
                    div()
                        .w(px(TREE_KEY_WIDTH))
                        .flex_shrink_0()
                        .pl(px(8. + node.depth as f32 * TREE_INDENT))
                        .pr(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(caret(node.expandable, node.expanded))
                        .child(type_badge(node.type_name))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(content(if node.depth == 0 { 0.9 } else { 0.8 }))
                                .child(node.key.clone()),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .border_l_1()
                        .border_color(content(0.04))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(ink_color(node.ink))
                                .child(node.value.clone()),
                        ),
                )
                .child(
                    div()
                        .w(px(TREE_TYPE_WIDTH))
                        .flex_shrink_0()
                        .h_full()
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .border_l_1()
                        .border_color(content(0.04))
                        .text_color(content(0.45))
                        .child(node.type_name),
                )
                .into_any_element(),
        )
    }

    /// Compass's List view: one card per document, its fields as
    /// `key: value` lines, nested objects and arrays opening in place.
    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let cards = self.documents.iter().enumerate().map(|(index, document)| {
            let mut nodes = Vec::new();
            bson_view::flatten(
                document,
                &index.to_string(),
                0,
                Style::Compass,
                &self.expanded,
                &mut nodes,
            );
            let lines = nodes.into_iter().enumerate().map(|(line, node)| {
                let path = node.path.clone();
                div()
                    .id(SharedString::from(format!("mongster-list-{index}-{line}")))
                    .min_h(px(22.))
                    .pl(px(node.depth as f32 * TREE_INDENT))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded_sm()
                    .on_mouse_down(MouseButton::Right, {
                        let path = path.clone();
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            if let Some(target) = Target::from_node(&path) {
                                cx.stop_propagation();
                                this.open_menu(target, event.position, window, cx);
                            }
                        })
                    })
                    .when(node.expandable, |d| {
                        d.cursor_pointer().hover(|s| s.bg(content(0.04))).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_expanded(path.clone(), cx)
                            }),
                        )
                    })
                    .child(caret(node.expandable, node.expanded))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.8))
                            .child(format!("{}:", node.key)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(ink_color(node.ink))
                            .child(node.value),
                    )
            });
            document_card(
                index,
                document,
                lines.map(IntoElement::into_any_element).collect(),
                self.find_mark(index),
            )
        });
        scroll_column("mongster-list", cards.collect(), &self.cards_scroll)
    }

    /// Mongster's Text view: every document printed as the shell prints it,
    /// under a `/* n */` comment.
    fn text(&self, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        div()
            .flex_1()
            .min_h_0()
            .rounded_lg()
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.02))
            .py(px(8.))
            .font_family(crate::fonts::mono())
            .text_size(px(12.))
            .flex()
            .flex_col()
            .child(
                uniform_list(
                    "mongster-text",
                    self.text_lines.len(),
                    move |range, _, cx| {
                        entity.update(cx, |this, _| {
                            range
                                .filter_map(|index| this.text_lines.get(index).cloned())
                                .map(|line| {
                                    div()
                                        .h(px(TEXT_LINE_HEIGHT))
                                        .px(px(14.))
                                        .whitespace_nowrap()
                                        .child(json_line(line))
                                        .into_any_element()
                                })
                                .collect::<Vec<_>>()
                        })
                    },
                )
                .track_scroll(&self.text_scroll)
                .flex_1()
                .min_h_0(),
            )
            .into_any_element()
    }

    /// Compass's JSON view: one card per document, as Extended JSON.
    fn json(&self, _: &mut Context<Self>) -> AnyElement {
        let cards = self.documents.iter().enumerate().map(|(index, document)| {
            let lines = bson_view::json_text(document)
                .into_iter()
                .map(|line| {
                    div()
                        .min_h(px(TEXT_LINE_HEIGHT))
                        .whitespace_nowrap()
                        .child(json_line(line.into()))
                        .into_any_element()
                })
                .collect();
            document_card(index, document, lines, self.find_mark(index))
        });
        scroll_column("mongster-json", cards.collect(), &self.cards_scroll)
    }

    /// The header row: `#`, then each field with its sort caret and a drag
    /// edge on its right.
    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .flex()
            .bg(content(0.03))
            .border_b_1()
            .border_color(content(0.08))
            .font_family(crate::fonts::mono())
            .text_size(px(12.))
            .font_weight(FontWeight::BOLD)
            .text_color(content(0.75))
            .child(
                div()
                    .w(px(INDEX_WIDTH))
                    .flex_shrink_0()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_color(content(0.35))
                    .child("#"),
            )
            .children(self.columns.iter().enumerate().map(|(index, column)| {
                // The last column closes the grid with a line on its right.
                let last = index + 1 == self.columns.len();
                let sorted = self
                    .sort
                    .as_ref()
                    .filter(|(field, _)| *field == column.name)
                    .map(|(_, direction)| *direction);
                div()
                    .id(("mongster-th", index))
                    .relative()
                    .w(px(column.width))
                    .flex_shrink_0()
                    .h_full()
                    .pl(px(10.))
                    .pr(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .cursor_pointer()
                    .border_l_1()
                    .when(last, |d| d.border_r_1())
                    .border_color(content(0.05))
                    .hover(|s| s.bg(content(0.04)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_sort(index, cx)))
                    .child(div().min_w_0().truncate().child(column.name.clone()))
                    .when_some(sorted, |d, direction| {
                        d.child(
                            icon(
                                if direction == 1 {
                                    "chevron-up"
                                } else {
                                    "chevron-down"
                                },
                                11.,
                            )
                            .text_color(content(0.6)),
                        )
                    })
                    .child(
                        // The drag edge that widens the column.
                        div()
                            .id(("mongster-th-resize", index))
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right(px(-3.))
                            .w(px(7.))
                            .cursor_col_resize()
                            .hover(|s| s.bg(content(0.12)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(column) = this.columns.get(index) {
                                        this.resizing = Some((
                                            index,
                                            f32::from(event.position.x),
                                            column.width,
                                        ));
                                    }
                                }),
                            )
                            .on_click(|_, _, cx| cx.stop_propagation()),
                    )
            }))
            .into_any_element()
    }

    /// One document's row in the table.
    fn row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected == Some(index);
        let cells = self.rows.get(index).cloned().unwrap_or_default();
        div()
            .id(("mongster-row", index))
            .h(px(ROW_HEIGHT))
            .flex()
            .border_b_1()
            .border_color(content(0.05))
            .font_family(crate::fonts::mono())
            .text_size(px(12.))
            .when(selected, |d| d.bg(content(0.08)))
            .map(|d| match self.find_mark(index) {
                2 => d.bg(accent_color().opacity(0.2)),
                1 => d.bg(accent_color().opacity(0.08)),
                _ => d,
            })
            .when(!selected, |d| d.hover(|s| s.bg(content(0.04))))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(index);
                cx.notify();
            }))
            .child(
                div()
                    .w(px(INDEX_WIDTH))
                    .flex_shrink_0()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_color(content(0.3))
                    .child((self.skip + index as u64 + 1).to_string()),
            )
            .children(
                self.columns
                    .iter()
                    .zip(cells)
                    .enumerate()
                    .map(|(column, (header, cell))| {
                        let name = header.name.to_string();
                        div()
                            .id(("mongster-cell", index * 1000 + column))
                            .flex_shrink_0()
                            .h_full()
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.selected = Some(index);
                                    let target = Target {
                                        document: Some(index),
                                        path: vec![name.clone()],
                                    };
                                    this.open_menu(target, event.position, window, cx);
                                }),
                            )
                            .child(cell_view(
                                index,
                                column,
                                header.width,
                                column + 1 == self.columns.len(),
                                cell,
                            ))
                    }),
            )
            .into_any_element()
    }

    /// The table virtualizes rows and scrolls horizontally.
    fn table(&self, cx: &mut Context<Self>) -> AnyElement {
        let total_width = INDEX_WIDTH + self.columns.iter().map(|c| c.width).sum::<f32>();
        let entity = cx.entity();
        div()
            .id("mongster-table")
            .flex_1()
            .min_h_0()
            .rounded_lg()
            .border_1()
            .border_color(content(0.08))
            .overflow_x_scroll()
            // GPUI otherwise turns a vertical wheel into a horizontal scroll
            // here, and the rows below turn a horizontal one vertical, so
            // both moved at once: each scrolls only along its own axis.
            .restrict_scroll_to_axis()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some((column, start, width)) = this.resizing else {
                    return;
                };
                if event.pressed_button != Some(MouseButton::Left) {
                    this.resizing = None;
                    return;
                }
                if let Some(header) = this.columns.get_mut(column) {
                    let delta = f32::from(event.position.x) - start;
                    header.width = (width + delta).max(MIN_COLUMN);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.resizing = None),
            )
            .child(
                div()
                    .w(px(total_width))
                    .min_w_full()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.header(cx))
                    .child(
                        uniform_list("mongster-rows", self.rows.len(), move |range, _, cx| {
                            entity.update(cx, |this, cx| {
                                range.map(|index| this.row(index, cx)).collect::<Vec<_>>()
                            })
                        })
                        .track_scroll(&self.scroll)
                        .map(|mut rows| {
                            rows.style().restrict_scroll_to_axis = Some(true);
                            rows
                        })
                        .flex_1()
                        .min_h_0(),
                    ),
            )
            .into_any_element()
    }
}

impl CollectionView {
    /// Compass's tabs over a collection's pages.
    /// Compass's tabs over the collection; in the classic shape, nothing on
    /// its documents and, on another page, its name and a way back.
    fn page_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.settings.pages == Style::Classic {
            if self.tab_page == CollectionPage::Documents {
                return div().into_any_element();
            }
            let title = match self.tab_page {
                CollectionPage::Aggregations => "Aggregations",
                CollectionPage::Schema => "Schema",
                _ => "Validation",
            };
            return div()
                .flex_shrink_0()
                .h(px(36.))
                .flex()
                .items_center()
                .gap(px(10.))
                .border_b_1()
                .border_color(content(0.07))
                .child(
                    div()
                        .id("mongster-page-back")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(12.))
                        .text_color(content(0.55))
                        .cursor_pointer()
                        .hover(|s| s.text_color(content(0.9)))
                        .child(icon("chevron-left", 12.).text_color(content(0.55)))
                        .child("Documents")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_page(CollectionPage::Documents, cx)
                        })),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.95))
                        .child(format!("{}.{} · {title}", self.database, self.collection)),
                )
                .into_any_element();
        }
        let pages = [
            (CollectionPage::Documents, "Documents"),
            (CollectionPage::Aggregations, "Aggregations"),
            (CollectionPage::Schema, "Schema"),
            (CollectionPage::Validation, "Validation"),
        ];
        div()
            .flex_shrink_0()
            .h(px(36.))
            .flex()
            .items_end()
            .gap(px(18.))
            .border_b_1()
            .border_color(content(0.07))
            .children(pages.map(|(page, text)| {
                let on = self.tab_page == page;
                div()
                    .id(SharedString::from(format!("mongster-page-{text}")))
                    .h_full()
                    .flex()
                    .items_center()
                    .border_b_2()
                    .border_color(if on { picked_accent() } else { content(0.) })
                    .text_size(px(13.))
                    .text_color(if on { content(0.95) } else { content(0.55) })
                    .cursor_pointer()
                    .hover(|s| s.text_color(content(0.9)))
                    .child(text)
                    .on_click(cx.listener(move |this, _, _, cx| this.open_page(page, cx)))
            }))
            .into_any_element()
    }

    pub(crate) fn open_page(&mut self, page: CollectionPage, cx: &mut Context<Self>) {
        let (client, database, collection) = (
            self.client.clone(),
            self.database.clone(),
            self.collection.clone(),
        );
        match page {
            CollectionPage::Aggregations if self.aggregations.is_none() => {
                self.aggregations = Some(cx.new(|cx| {
                    super::pages::AggregationsView::new(client, database, collection, cx)
                }));
            }
            CollectionPage::Schema if self.schema.is_none() => {
                self.schema =
                    Some(cx.new(|_| super::pages::SchemaView::new(client, database, collection)));
            }
            CollectionPage::Validation if self.validation.is_none() => {
                self.validation =
                    Some(cx.new(|cx| {
                        super::pages::ValidationView::new(client, database, collection, cx)
                    }));
            }
            _ => {}
        }
        self.tab_page = page;
        cx.notify();
    }
}

impl Render for CollectionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let other = match self.tab_page {
            CollectionPage::Documents => None,
            CollectionPage::Aggregations => self.aggregations.clone().map(|v| v.into_any_element()),
            CollectionPage::Schema => self.schema.clone().map(|v| v.into_any_element()),
            CollectionPage::Validation => self.validation.clone().map(|v| v.into_any_element()),
        };
        if let Some(page) = other {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(12.))
                .px(px(24.))
                .pb(px(12.))
                .child(self.page_tabs(cx))
                .child(page)
                .into_any_element();
        }
        let tabs = self.page_tabs(cx);
        self.hook_focus(window, cx);
        let query = div()
            .relative()
            .flex_shrink_0()
            .child(match self.settings.query {
                Style::Classic => self.classic_query(cx),
                Style::Compass => self.compass_query(cx),
            })
            .children(self.favorites_dropdown(cx));
        let toolbar = self.toolbar(cx);
        let results = self.results(cx);
        let footer = self.footer(cx);
        let script_alone =
            self.script_output.is_some() && self.documents.is_empty() && !self.loading;
        let find_bar = self.find.as_ref().map(|field| {
            let searched = !field.read(cx).content.trim().is_empty();
            find::bar(
                field,
                self.find_index,
                self.find_documents.len(),
                searched,
                cx,
                |this: &mut Self, backwards, cx| this.step_find(backwards, cx),
                |this: &mut Self, window, cx| this.close_find(window, cx),
            )
        });
        let logs = self.logs_open.then(|| self.logs_panel(cx));
        let export = self
            .export_menu
            .as_ref()
            .map(|(menu, _)| menu_popover(menu, Anchor::Slot(self.export_anchor.clone()), cx));
        let menu = self
            .menu
            .as_ref()
            .map(|(menu, position, _)| menu_popover(menu, Anchor::Point(*position), cx));
        let history = self.queries_open.then(|| self.queries_panel(cx));
        let dialog = self.dialog.clone().map(|dialog| {
            let view = cx.weak_entity();
            modal::window_overlay(
                window,
                modal::overlay("mongster-document", dialog, move |_, cx| {
                    let _ = view.update(cx, |this, cx| this.close_dialog(cx));
                }),
            )
        });
        let confirm = self.confirm_delete.map(|row| {
            let summary = self
                .documents
                .get(row)
                .and_then(|document| document.get("_id"))
                .map(|id| bson_view::summary(id, Style::Classic))
                .unwrap_or_default();
            let cancel = cx.listener(|this, _, _, cx| {
                this.confirm_delete = None;
                cx.notify();
            });
            let delete = cx.listener(move |this, _, _, cx| this.delete(row, cx));
            let view = cx.weak_entity();
            modal::window_overlay(
                window,
                modal::overlay(
                    "mongster-delete",
                    delete_card(summary, cancel, delete),
                    move |_, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.confirm_delete = None;
                            cx.notify();
                        });
                    },
                ),
            )
        });
        let import = self.import_pending.as_ref().map(|(path, documents)| {
            let count = documents.len();
            let noun = if count == 1 { "document" } else { "documents" };
            let body = format!(
                "Insert {count} {noun} from {} into {}.{}? Documents whose _id is already there are refused, and the import stops at the first one.",
                path.display(),
                self.database,
                self.collection
            );
            let cancel = cx.listener(|this, _, _, cx| {
                this.import_pending = None;
                cx.notify();
            });
            let go = cx.listener(|this, _, _, cx| this.import(cx));
            let view = cx.weak_entity();
            modal::window_overlay(
                window,
                modal::overlay(
                    "mongster-import",
                    super::object_dialog::confirm_card("Import", body, "Import", cancel, go),
                    move |_, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.import_pending = None;
                            cx.notify();
                        });
                    },
                ),
            )
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(24.))
            .pb(px(6.))
            .key_context(find::RESULTS_CONTEXT)
            .on_action(cx.listener(Self::open_find))
            .on_action(cx.listener(|this, _: &FindPrevious, _, cx| this.step_find(true, cx)))
            .on_action(cx.listener(|this, _: &CloseFind, window, cx| this.close_find(window, cx)))
            .on_action(cx.listener(|this, _: &TreeView, _, cx| this.set_mode(Mode::Tree, cx)))
            .on_action(cx.listener(|this, _: &TableView, _, cx| this.set_mode(Mode::Table, cx)))
            .on_action(cx.listener(|this, _: &TextView, _, cx| this.set_mode(Mode::Text, cx)))
            .child(tabs)
            .child(query)
            .child(toolbar)
            .children(self.script_panel(cx))
            .children(find_bar)
            .child(
                // A right-click off any document, even in an empty
                // collection, still offers to insert one. A script that
                // left no documents gives its room to the output.
                div()
                    .when(!script_alone, |d| d.flex_1().min_h_0())
                    .flex()
                    .flex_col()
                    // A click on the results gives them the keyboard, for
                    // Ctrl+F.
                    .track_focus(&self.focus)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            let target = Target {
                                document: None,
                                path: Vec::new(),
                            };
                            this.open_menu(target, event.position, window, cx);
                        }),
                    )
                    .child(results),
            )
            .children(logs)
            .child(footer)
            .children(menu)
            .children(export)
            .children(history)
            .children(dialog)
            .children(confirm)
            .children(import)
            .into_any_element()
    }
}

/// The theme's syntax colours over shell or JSON text: keys as properties
/// (quoted or bare), strings in either quote, numbers, `true`/`false`/`null`
/// as keywords, anything called — `find(`, `ObjectId(` — as a call, and the
/// brackets quieter. It colours both Mongster's query line and the JSON views.
pub(crate) fn query_highlights(text: &str) -> Vec<(std::ops::Range<usize>, Hsla)> {
    let colour = |name: &str| syntax_color(&format!("var(--syntax-{name})"));
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    // Whether what comes next, past spaces, is a colon: the mark of a key.
    let key_follows = |from: usize| {
        let mut next = from;
        while next < bytes.len() && bytes[next] == b' ' {
            next += 1;
        }
        bytes.get(next) == Some(&b':')
    };
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'"' || c == b'\'' {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != c {
                i += if bytes[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + 1).min(bytes.len());
            let name = if key_follows(i) { "property" } else { "string" };
            out.push((start..i, colour(name)));
        } else if c.is_ascii_digit()
            || (c == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'+' | b'-'))
            {
                i += 1;
            }
            out.push((start..i, colour("number")));
        } else if c.is_ascii_alphabetic() || c == b'$' || c == b'_' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'$' || bytes[i] == b'_')
            {
                i += 1;
            }
            let word = &text[start..i];
            if matches!(word, "true" | "false" | "null") {
                out.push((start..i, colour("keyword")));
            } else if bytes.get(i) == Some(&b'(') {
                out.push((start..i, colour("callable")));
            } else if key_follows(i) {
                out.push((start..i, colour("property")));
            } else if word == "db" {
                out.push((start..i, colour("keyword")));
            }
        } else {
            if matches!(
                c,
                b'{' | b'}' | b'[' | b']' | b',' | b':' | b'(' | b')' | b'.'
            ) {
                out.push((i..i + 1, content(0.45)));
            }
            i += 1;
        }
    }
    out
}

/// A line of the JSON views in the theme's syntax colours, `/* n */` as a
/// comment.
pub(crate) fn json_line(line: SharedString) -> AnyElement {
    let highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> =
        if line.trim_start().starts_with("/*") {
            vec![(
                0..line.len(),
                HighlightStyle {
                    color: Some(syntax_color("var(--syntax-comment)")),
                    ..Default::default()
                },
            )]
        } else {
            query_highlights(&line)
                .into_iter()
                .map(|(range, color)| {
                    (
                        range,
                        HighlightStyle {
                            color: Some(color),
                            ..Default::default()
                        },
                    )
                })
                .collect()
        };
    div()
        .text_color(content(0.85))
        .child(StyledText::new(line).with_highlights(highlights))
        .into_any_element()
}

/// A skip or limit field in Mongster's pager.
fn pager_field(input: Entity<Input>, label: &'static str) -> AnyElement {
    div()
        .w(px(56.))
        .h(px(24.))
        .flex_shrink_0()
        .rounded_md()
        .border_1()
        .border_color(content(0.1))
        .bg(content(0.04))
        .px(px(4.))
        .flex()
        .items_center()
        .font_family(crate::fonts::mono())
        .id(label)
        .tooltip(label_tooltip(label))
        .child(input)
        .into_any_element()
}

/// Mongster's type icon before a Tree key: a small framed tag holding the
/// type's mark — `{}` an object, `[]` an array, `""` a string — in one ink.
pub(crate) fn type_badge(type_name: &str) -> AnyElement {
    let mark = match type_name {
        "Object" => "{}",
        "Array" => "[]",
        "String" => "\"\"",
        "Int32" | "Int64" | "Double" | "Decimal128" => "12",
        "Boolean" => "tf",
        "Date" => "dt",
        "ObjectId" => "id",
        "Null" | "Undefined" => "∅",
        "Binary" => "01",
        "Regex" => "/.",
        "Timestamp" => "ts",
        _ => "··",
    };
    div()
        .w(px(20.))
        .h(px(13.))
        .mr(px(4.))
        .flex_shrink_0()
        .rounded(px(3.))
        .border_1()
        .border_color(content(0.22))
        .bg(content(0.05))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(9.))
        .line_height(px(11.))
        .font_weight(FontWeight::BOLD)
        .text_color(content(0.6))
        .child(mark)
        .into_any_element()
}

/// The disclosure caret of a Tree or List line; a leaf keeps its space.
pub(crate) fn caret(expandable: bool, expanded: bool) -> AnyElement {
    div()
        .size(px(12.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .when(expandable, |d| {
            d.child(
                icon(
                    if expanded {
                        "caret-down"
                    } else {
                        "caret-right"
                    },
                    10.,
                )
                .text_color(content(0.55)),
            )
        })
        .into_any_element()
}

/// A value's ink: the theme's syntax colour for its role.
pub(crate) fn ink_color(ink: Ink) -> Hsla {
    match ink {
        Ink::Text => syntax_color("var(--syntax-string)"),
        Ink::Number => syntax_color("var(--syntax-number)"),
        Ink::Keyword => syntax_color("var(--syntax-keyword)"),
        Ink::Muted => content(0.5),
        Ink::Plain => content(0.85),
    }
}

/// A document's card in Compass's List and JSON views, with a button that
/// copies the whole document as Extended JSON.
fn document_card(
    index: usize,
    document: &Document,
    lines: Vec<AnyElement>,
    mark: u8,
) -> AnyElement {
    let group: SharedString = format!("mongster-card-{index}").into();
    let json = bson_view::json_text(document).join("\n");
    div()
        .group(group.clone())
        .relative()
        .flex_shrink_0()
        .rounded_lg()
        .border_1()
        .border_color(match mark {
            2 => accent_color(),
            1 => accent_color().opacity(0.45),
            _ => content(0.08),
        })
        .bg(content(0.02))
        .px(px(14.))
        .py(px(10.))
        .font_family(crate::fonts::mono())
        .text_size(px(12.))
        .flex()
        .flex_col()
        .children(lines)
        .child(
            div()
                .id(("mongster-card-copy", index))
                .absolute()
                .top(px(8.))
                .right(px(8.))
                .size(px(24.))
                .rounded_md()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .invisible()
                .group_hover(group, |s| s.visible())
                .hover(|s| s.bg(content(0.1)))
                .tooltip(label_tooltip("Copy document"))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(json.clone()))
                })
                .child(icon("response-copy", 13.).text_color(content(0.5))),
        )
        .into_any_element()
}

/// A scrolling column of document cards.
fn scroll_column(id: &'static str, cards: Vec<AnyElement>, scroll: &ScrollHandle) -> AnyElement {
    div()
        .id(id)
        .track_scroll(scroll)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(8.))
        .children(cards)
        .into_any_element()
}

/// One table cell: the chip of a hidden type, the value cut to one line,
/// and a copy button that shows on hover.
fn cell_view(row: usize, column: usize, width: f32, last: bool, cell: Cell) -> AnyElement {
    let group: SharedString = format!("mongster-td-{row}-{column}").into();
    let chip = match cell.kind {
        Kind::ObjectId => Some("ObjectId"),
        Kind::Date => Some("Date"),
        Kind::Object => Some("Object"),
        Kind::Array => Some("Array"),
        _ => None,
    };
    let ink = match cell.kind {
        Kind::Missing => content(0.2),
        Kind::Null | Kind::Bool => syntax_color("var(--syntax-keyword)"),
        Kind::Number => syntax_color("var(--syntax-number)"),
        Kind::Text => syntax_color("var(--syntax-string)"),
        Kind::Object | Kind::Array => content(0.55),
        _ => content(0.85),
    };
    let copy = cell.text.clone();
    div()
        .group(group.clone())
        .w(px(width))
        .flex_shrink_0()
        .h_full()
        .pl(px(10.))
        .pr(px(4.))
        .flex()
        .items_center()
        .gap(px(6.))
        .overflow_hidden()
        .border_l_1()
        .when(last, |d| d.border_r_1())
        .border_color(content(0.04))
        .when_some(chip, |d, chip| {
            d.child(
                div()
                    .flex_shrink_0()
                    .px(px(4.))
                    .rounded_sm()
                    .bg(content(0.07))
                    .text_size(px(10.))
                    .text_color(content(0.6))
                    .child(chip),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(ink)
                .child(cell.text),
        )
        .when(cell.kind != Kind::Missing, |d| {
            d.child(
                div()
                    .id(("mongster-copy", row * 1000 + column))
                    .flex_shrink_0()
                    .size(px(20.))
                    .rounded_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .hover(|s| s.bg(content(0.1)))
                    .tooltip(label_tooltip("Copy value"))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                    })
                    .child(icon("response-copy", 12.).text_color(content(0.5))),
            )
        })
        .into_any_element()
}

/// What shows instead of the results: loading, an empty collection, or a
/// query that matched nothing.
fn empty_state(loading: bool, empty_collection: bool) -> AnyElement {
    let (title, line) = if loading {
        ("Loading documents…", "")
    } else if empty_collection {
        (
            "This collection has no data",
            "Documents inserted into it will show here.",
        )
    } else {
        (
            "No documents match the query",
            "Change the query or press Reset to see every document.",
        )
    };
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .child(
            div()
                .size(px(56.))
                .rounded_xl()
                .border_1()
                .border_color(content(0.08))
                .bg(content(0.03))
                .flex()
                .items_center()
                .justify_center()
                .child(icon("db-collection", 24.).text_color(content(0.4))),
        )
        .child(
            div()
                .pt(px(4.))
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(content(0.9))
                .child(title),
        )
        .when(!line.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(13.))
                    .text_color(content(0.5))
                    .child(line),
            )
        })
        .into_any_element()
}

/// Lays documents out as a table: the top-level fields in the order they
/// first appear (`_id` first), and one cell per field for every document.
fn tabulate(documents: &[Document]) -> (Vec<String>, Vec<Vec<Cell>>) {
    let mut names: Vec<String> = Vec::new();
    for document in documents {
        for key in document.keys() {
            if !names.iter().any(|name| name == key) {
                names.push(key.clone());
            }
        }
    }
    if let Some(index) = names.iter().position(|name| name == "_id") {
        let id = names.remove(index);
        names.insert(0, id);
    }
    let rows = documents
        .iter()
        .map(|document| names.iter().map(|name| cell(document.get(name))).collect())
        .collect();
    (names, rows)
}

fn cell(value: Option<&Bson>) -> Cell {
    let (text, kind) = match value {
        None => ("—".to_owned(), Kind::Missing),
        Some(Bson::Null) => ("null".to_owned(), Kind::Null),
        Some(Bson::Boolean(value)) => (value.to_string(), Kind::Bool),
        Some(Bson::Int32(value)) => (value.to_string(), Kind::Number),
        Some(Bson::Int64(value)) => (value.to_string(), Kind::Number),
        Some(Bson::Double(value)) => (value.to_string(), Kind::Number),
        Some(Bson::Decimal128(value)) => (value.to_string(), Kind::Number),
        Some(Bson::String(value)) => (value.replace('\n', " "), Kind::Text),
        Some(Bson::ObjectId(value)) => (value.to_hex(), Kind::ObjectId),
        Some(Bson::DateTime(value)) => (bson_view::date_text(value), Kind::Date),
        Some(Bson::Document(value)) => (
            format!(
                "{} {}",
                value.len(),
                if value.len() == 1 { "field" } else { "fields" }
            ),
            Kind::Object,
        ),
        Some(Bson::Array(value)) => (
            format!(
                "{} {}",
                value.len(),
                if value.len() == 1 {
                    "element"
                } else {
                    "elements"
                }
            ),
            Kind::Array,
        ),
        Some(other) => (
            other.clone().into_relaxed_extjson().to_string(),
            Kind::Other,
        ),
    };
    Cell {
        text: text.into(),
        kind,
    }
}

/// A column wide enough for its name and the first values it holds.
fn fit_width(name: &str, rows: &[Vec<Cell>], index: usize) -> f32 {
    let widest = rows
        .iter()
        .take(50)
        .filter_map(|row| row.get(index))
        .map(|cell| {
            let chip = match cell.kind {
                Kind::ObjectId => 9,
                Kind::Date | Kind::Object | Kind::Array => 7,
                _ => 0,
            };
            cell.text.chars().count() + chip
        })
        .max()
        .unwrap_or(0)
        .max(name.chars().count() + 2);
    (widest as f32 * CHAR_WIDTH + 44.).clamp(MIN_COLUMN, MAX_COLUMN)
}

/// Compass's card over the document count: the collection's size, from
/// what the storage engine keeps.
struct StatsTooltip(Option<mongo::CollectionStats>);

impl Render for StatsTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let card = div()
            .px(px(10.))
            .py(px(8.))
            .rounded_md()
            .bg(pane_fill())
            .border_1()
            .border_color(content(0.15))
            .text_size(px(12.))
            .text_color(content(1.));
        let Some(stats) = self.0 else {
            return card
                .text_color(content(0.6))
                .child("Reading the collection's statistics…");
        };
        let row = |label: &'static str, value: String| {
            div()
                .flex()
                .justify_between()
                .gap(px(24.))
                .child(div().text_color(content(0.55)).child(label))
                .child(div().font_family(crate::fonts::mono()).child(value))
        };
        card.min_w(px(240.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(row("Documents", thousands(stats.count)))
            .child(row("Total size", bytes(stats.size)))
            .child(row("Avg. document size", bytes(stats.avg_document_size)))
            .child(row("Storage size", bytes(stats.storage_size)))
            .child(row("Free storage size", bytes(stats.free_storage_size)))
            .child(div().h(px(1.)).my(px(3.)).bg(content(0.1)))
            .child(row("Indexes", thousands(stats.indexes)))
            .child(row("Total index size", bytes(stats.index_size)))
    }
}

/// A count with thousands separators: `2,000,001`.
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A size as Compass writes it, in powers of a thousand: `2.64 GB`.
pub(crate) fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1000. && unit < UNITS.len() - 1 {
        value /= 1000.;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

/// `text` cut to `max` characters, with an ellipsis when cut.
fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
}

/// A document count in short, as a badge shows it: 950, 1.2K, 2M, 3.4B.
fn compact_count(count: u64) -> String {
    let short = |value: f64, unit: &str| {
        let text = if value < 10. {
            format!("{:.1}", (value * 10.).floor() / 10.)
        } else {
            format!("{}", value.floor())
        };
        format!("{}{unit}", text.trim_end_matches(".0"))
    };
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => short(count as f64 / 1e3, "K"),
        1_000_000..1_000_000_000 => short(count as f64 / 1e6, "M"),
        _ => short(count as f64 / 1e9, "B"),
    }
}

#[cfg(test)]
mod count_tests {
    #[test]
    fn counts_read_in_short() {
        use super::compact_count as c;
        assert_eq!(c(0), "0");
        assert_eq!(c(999), "999");
        assert_eq!(c(1_000), "1K");
        assert_eq!(c(1_250), "1.2K");
        assert_eq!(c(25_999), "25K");
        assert_eq!(c(999_999), "999K");
        assert_eq!(c(2_000_000), "2M");
        assert_eq!(c(3_450_000_000), "3.4B");
    }
}
