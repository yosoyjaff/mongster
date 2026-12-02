//! Mongster's settings: the rail turns into the sections' navigation with
//! Back to app at its foot, and the page fills the pane.
//!
//! - Appearance: the theme, workspace theme and accent.
//! - Collections: which query input and which results views a collection
//!   opens with, each in its classic or its Compass shape.
//! - Import: connections from legacy settings and MongoDB Compass.
//!
//! The choice lives in a GPUI global so every open collection follows it at
//! once, and in the SQLite store so it outlives the app.
use super::store::Store;
use crate::settings::{ACCENTS, PALETTES, Preferences, swatch};
use crate::theme::*;
use gpui::{
    AnyElement, App, Context, FontWeight, Global, Role, SharedString, Window, div, prelude::*, px,
    rgb,
};
use serde::{Deserialize, Serialize};

use super::import::{Found, Source};
use super::shell::AppShell;
use crate::modal;

const SETTING_KEY: &str = "mongster.settings";

/// Which app a piece of the collection page takes its shape from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) enum Style {
    #[default]
    Classic,
    Compass,
}

/// The view a collection opens on. Custom opens on the one last picked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) enum DefaultView {
    Custom,
    Tree,
    #[default]
    Table,
    Text,
}

/// The time zone dates show in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) enum DateZone {
    #[default]
    Utc,
    Local,
}

/// The settings' pages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Section {
    Appearance,
    Collections,
    Import,
    Security,
    About,
}

impl Section {
    const ALL: [Section; 5] = [
        Section::Appearance,
        Section::Collections,
        Section::Import,
        Section::Security,
        Section::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::Appearance => "Appearance",
            Section::Collections => "Collections",
            Section::Import => "Import",
            Section::Security => "Security",
            Section::About => "About",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::Appearance => "palette",
            Section::Collections => "db-collection",
            Section::Import => "download",
            Section::Security => "square-lock",
            Section::About => "info-circle",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct AppSettings {
    /// Mongster's shell line, `db.getCollection('…').find({})`, or
    /// Compass's filter bar.
    #[serde(default)]
    pub query: Style,
    /// The classic Tree, Table and JSON views, or Compass's List, JSON and
    /// Table views.
    #[serde(default)]
    pub view: Style,
    /// Mongster opens a collection on its documents, with Aggregations,
    /// Schema and Validation in its right-click menu; Compass shows them
    /// as tabs over it.
    #[serde(default)]
    pub pages: Style,
    /// The theme: `system`, `dark` or `light`.
    #[serde(default = "default_theme")]
    pub theme: String,
    /// One of the workspace theme presets.
    #[serde(default = "default_workspace_theme")]
    pub workspace_theme: String,
    /// The accent, as `#rrggbb`; none keeps the theme's own.
    #[serde(default)]
    pub accent: Option<String>,
    /// What the connections tree shows under each server.
    #[serde(default)]
    pub sidebar: SidebarSettings,
    /// Whether the favorite queries drop down under the query box when it
    /// is focused and untouched.
    #[serde(default = "default_true")]
    pub query_favorites: bool,
    /// The view a collection opens on.
    #[serde(default)]
    pub default_view: DefaultView,
    /// Whether dates show in UTC or in the computer's time zone.
    #[serde(default)]
    pub dates: DateZone,
}

fn default_true() -> bool {
    true
}

/// The parts of the connections tree that can be hidden, from the rail's
/// view menu. Everything shows until it is turned off.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SidebarSettings {
    /// The server's own databases, admin and local, in their System folder.
    pub system_databases: bool,
    /// A database's `system.*` collections, in their System folder.
    pub system_collections: bool,
    /// A collection's Indexes folder, behind its caret.
    pub indexes: bool,
    /// A database's stored functions (`system.js`).
    pub functions: bool,
    /// A database's users and their roles.
    pub users: bool,
}

impl Default for SidebarSettings {
    fn default() -> Self {
        Self {
            system_databases: true,
            system_collections: true,
            indexes: true,
            functions: true,
            users: true,
        }
    }
}

fn default_theme() -> String {
    Preferences::default().theme
}

fn default_workspace_theme() -> String {
    Preferences::default().workspace_theme
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            query: Style::default(),
            view: Style::default(),
            pages: Style::default(),
            theme: default_theme(),
            workspace_theme: default_workspace_theme(),
            accent: None,
            sidebar: SidebarSettings::default(),
            query_favorites: true,
            default_view: DefaultView::default(),
            dates: DateZone::default(),
        }
    }
}

impl Global for AppSettings {}

impl AppSettings {
    pub(crate) fn load(store: &Store) -> Self {
        store
            .setting(SETTING_KEY)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub(crate) fn save(&self, store: &Store) {
        if let Ok(raw) = serde_json::to_string(self) {
            let _ = store.save_setting(SETTING_KEY, &raw);
        }
    }

    /// Hands the date setting to the value formatting, which has no access
    /// to the GPUI global.
    pub(crate) fn apply_dates(&self) {
        super::bson_view::LOCAL_DATES.store(
            self.dates == DateZone::Local,
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    /// The theme's preferences with the chosen appearance in them.
    fn preferences(&self, system_light: bool) -> Preferences {
        let mut preferences = Preferences {
            theme: self.theme.clone(),
            accent_color: self.accent.clone(),
            ..Preferences::default()
        };
        preferences.apply_workspace_theme(self.workspace_theme.clone());
        let light = self.theme == "light" || (self.theme == "system" && system_light);
        if light {
            // The theme tints its light surfaces with the hue of the theme's
            // dark one. Compass's navy, at full saturation, would turn the
            // window sky blue and its white dialogs warm beside it; the light
            // preset's own tint keeps the window as near white as the theme.
            let surface: gpui::Hsla =
                gpui::rgb(crate::settings::palette(&self.workspace_theme, true).surface).into();
            preferences.theme_hue = (surface.h * 360.).round() as u32;
            preferences.theme_saturation = (surface.s * 100.).round() as u32;
        }
        preferences
    }
}

/// Paints with the chosen theme. Called every frame, so a change of the
/// system's appearance follows at once.
pub(crate) fn apply_theme(cx: &mut App) {
    let Some(settings) = cx.try_global::<AppSettings>() else {
        return;
    };
    let system_light = matches!(
        cx.window_appearance(),
        gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
    );
    if configure_project(
        &settings.preferences(system_light),
        None,
        system_light,
        false,
    ) {
        cx.refresh_windows();
    }
}

/// The rail while Settings is open: the sections, then Back to app, as
/// The settings navigation draws them.
pub(crate) fn nav(section: Section, cx: &mut Context<AppShell>) -> AnyElement {
    div()
        .id("mongster-settings-nav")
        .role(Role::Navigation)
        .aria_label("Settings")
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .id("mongster-settings-nav-scroll")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_px()
                .px_2()
                .pt_2()
                .pb_3()
                .child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.35))
                        .child("Settings"),
                )
                .children(Section::ALL.into_iter().map(|item| {
                    let active = item == section;
                    div()
                        .id(SharedString::from(format!(
                            "mongster-settings-nav-{}",
                            item.label()
                        )))
                        .role(Role::Button)
                        .aria_label(item.label())
                        .aria_selected(active)
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded_md()
                        .px_2()
                        .py(px(6.))
                        .cursor_pointer()
                        .map(|d| {
                            if active {
                                d.bg(content(0.1)).text_color(content(1.))
                            } else {
                                d.text_color(content(0.5))
                                    .hover(|s| s.bg(content(0.05)).text_color(content(1.)))
                            }
                        })
                        .child(
                            icon(item.icon(), 16.)
                                .opacity(0.7)
                                .text_color(content(if active { 1. } else { 0.5 })),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(px(14.))
                                .line_height(px(17.5))
                                .font_weight(FontWeight::MEDIUM)
                                .child(item.label()),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.open_settings(item, cx)))
                })),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_start()
                .px_2()
                .pt_1()
                .pb_2()
                .child(
                    div()
                        .id("mongster-settings-back")
                        .group("mongster-settings-back")
                        .role(Role::Button)
                        .aria_label("Back to app")
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(30.))
                        .px_2()
                        .rounded_full()
                        .text_color(content(0.35))
                        .cursor_pointer()
                        .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                        .child(
                            div()
                                .size(px(16.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    icon("chevron-left", 14.)
                                        .text_color(content(0.35))
                                        .group_hover("mongster-settings-back", |s| {
                                            s.text_color(content(1.))
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .pr_1()
                                .text_size(px(13.))
                                .line_height(px(16.))
                                .font_weight(FontWeight::MEDIUM)
                                .child("Back to app"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
                ),
        )
        .into_any_element()
}

/// The page of a section, laid out as a page header, then
/// titled cards whose rows pair a label with its control.
pub(crate) fn page(
    section: Section,
    settings: &AppSettings,
    window: &Window,
    cx: &mut Context<AppShell>,
) -> AnyElement {
    let (title, description, groups) = match section {
        Section::Appearance => (
            "Appearance",
            "The colours of Mongster: the theme, its preset and the accent.",
            vec![group(
                "Theme",
                vec![
                    row(
                        true,
                        "Theme",
                        "System follows the OS appearance.",
                        segmented(
                            "theme",
                            &settings.theme,
                            &[("system", "System"), ("dark", "Dark"), ("light", "Light")],
                            cx,
                            |settings, value| settings.theme = value.to_owned(),
                        ),
                    ),
                    row(
                        false,
                        "Workspace theme",
                        "Choose a color preset.",
                        workspace_themes(settings, window, cx),
                    ),
                    row(
                        false,
                        "Accent color",
                        "Tints buttons, selections and the open tab.",
                        accents(settings, cx),
                    ),
                ],
            )],
        ),
        Section::About => unreachable!("About has its own page, with the shell's update row"),
        Section::Security => unreachable!("Security is the shell's own view"),
        Section::Import => unreachable!("Import has its own page"),
        Section::Collections => (
            "Collections",
            "Choose how a collection is queried and shown: the classic shell way, or the way MongoDB Compass does.",
            vec![group(
                "Query and results",
                vec![
                    row(
                        true,
                        "Query input",
                        "Classic types the whole shell query, db.getCollection('…').find({}). Compass types only the filter.",
                        segmented(
                            "query",
                            style_value(settings.query),
                            &[("classic", "Classic"), ("compass", "Compass")],
                            cx,
                            |settings, value| settings.query = style_from(value),
                        ),
                    ),
                    row(
                        false,
                        "Favorite queries",
                        "Lists your favorite queries under the query box when you click into it, before you type.",
                        segmented(
                            "query-favorites",
                            if settings.query_favorites {
                                "show"
                            } else {
                                "hide"
                            },
                            &[("show", "Show"), ("hide", "Hide")],
                            cx,
                            |settings, value| settings.query_favorites = value == "show",
                        ),
                    ),
                    row(
                        false,
                        "Results view",
                        "Classic shows documents as a Tree, a Table or the shell's JSON. Compass shows them as a List, JSON or a Table.",
                        segmented(
                            "view",
                            style_value(settings.view),
                            &[("classic", "Classic"), ("compass", "Compass")],
                            cx,
                            |settings, value| settings.view = style_from(value),
                        ),
                    ),
                    row(
                        false,
                        "Collection pages",
                        "Classic opens a collection on its documents; Aggregations, Schema and Validation open from its right-click menu. Compass shows them as tabs over it.",
                        segmented(
                            "pages",
                            style_value(settings.pages),
                            &[("classic", "Classic"), ("compass", "Compass")],
                            cx,
                            |settings, value| settings.pages = style_from(value),
                        ),
                    ),
                    row(
                        false,
                        "Default view",
                        "The view a collection opens on. Custom opens on the one you picked last. F2, F3 and F4 switch to Tree, Table and JSON.",
                        segmented(
                            "default-view",
                            match settings.default_view {
                                DefaultView::Custom => "custom",
                                DefaultView::Tree => "tree",
                                DefaultView::Table => "table",
                                DefaultView::Text => "text",
                            },
                            &[
                                ("custom", "Custom"),
                                ("tree", "Tree"),
                                ("table", "Table"),
                                ("text", "JSON"),
                            ],
                            cx,
                            |settings, value| {
                                settings.default_view = match value {
                                    "custom" => DefaultView::Custom,
                                    "tree" => DefaultView::Tree,
                                    "text" => DefaultView::Text,
                                    _ => DefaultView::Table,
                                }
                            },
                        ),
                    ),
                    row(
                        false,
                        "Display dates in",
                        "UTC, as the server stores them, or the time zone of this computer.",
                        segmented(
                            "dates",
                            match settings.dates {
                                DateZone::Utc => "utc",
                                DateZone::Local => "local",
                            },
                            &[("utc", "UTC"), ("local", "Local time")],
                            cx,
                            |settings, value| {
                                settings.dates = if value == "local" {
                                    DateZone::Local
                                } else {
                                    DateZone::Utc
                                }
                            },
                        ),
                    ),
                ],
            )],
        ),
    };
    frame(title, description, groups)
}

/// A settings page: its title and description over its groups.
fn frame(title: &'static str, description: &'static str, groups: Vec<AnyElement>) -> AnyElement {
    div()
        .id("mongster-settings")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(32.))
        .py(px(28.))
        // Centred in the pane, as About is.
        .flex()
        .justify_center()
        .child(
            div()
                .w_full()
                .max_w(px(720.))
                .flex()
                .flex_col()
                .gap(px(32.))
                .child(
                    div()
                        .child(
                            div()
                                .text_size(px(20.))
                                .line_height(px(25.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(content(1.))
                                .child(title),
                        )
                        .child(
                            div()
                                .mt(px(6.))
                                .max_w(px(576.))
                                .text_size(px(13.))
                                .line_height(px(21.))
                                .text_color(content(0.45))
                                .child(description),
                        ),
                )
                .children(groups),
        )
        .into_any_element()
}

/// About, as Rama shows it: the logo over the name and what the app is,
/// then the facts about this build and the update row.
pub(crate) fn about(update: AnyElement) -> AnyElement {
    let platform = format!(
        "{} · {}",
        match std::env::consts::OS {
            "macos" => "macOS",
            "windows" => "Windows",
            "linux" => "Linux",
            other => other,
        },
        std::env::consts::ARCH
    );
    let fact = |first: bool, label: &'static str, value: String| {
        div()
            .flex()
            .items_center()
            .gap(px(24.))
            .px(px(16.))
            .py(px(12.))
            .when(!first, |d| d.border_t_1().border_color(content(0.05)))
            .child(
                div()
                    .w(px(120.))
                    .flex_shrink_0()
                    .text_size(px(13.))
                    .text_color(content(1.))
                    .child(label),
            )
            .child(
                div().flex_1().min_w_0().flex().justify_end().child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(content(0.55))
                        .child(value),
                ),
            )
            .into_any_element()
    };
    div()
        .id("mongster-settings")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(32.))
        .py(px(28.))
        .child(
            div().w_full().flex().justify_center().child(
                div()
                    .w_full()
                    .max_w(px(560.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .pt(px(16.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(4.))
                            .child(div().mb(px(16.)).child(super::welcome::logo(88.)))
                            .child(
                                div()
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(1.))
                                    .child("Mongster"),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(content(0.45))
                                    .child(env!("CARGO_PKG_DESCRIPTION")),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(24.))
                            .overflow_hidden()
                            .rounded_xl()
                            .border_1()
                            .border_color(content(0.1))
                            .bg(content(0.03))
                            .flex()
                            .flex_col()
                            .child(fact(true, "Version", env!("CARGO_PKG_VERSION").to_owned()))
                            .child(fact(false, "Platform", platform))
                            .child(fact(false, "License", env!("CARGO_PKG_LICENSE").to_owned()))
                            .child(
                                div()
                                    .id("mongster-about-repository")
                                    .cursor_pointer()
                                    .on_click(|_, _, cx| cx.open_url(env!("CARGO_PKG_REPOSITORY")))
                                    .child(fact(
                                        false,
                                        "Repository",
                                        env!("CARGO_PKG_REPOSITORY").to_owned(),
                                    )),
                            )
                            .child(update),
                    ),
            ),
        )
        .into_any_element()
}

fn style_value(style: Style) -> &'static str {
    match style {
        Style::Classic => "classic",
        Style::Compass => "compass",
    }
}

fn style_from(value: &str) -> Style {
    if value == "compass" {
        Style::Compass
    } else {
        Style::Classic
    }
}

/// The workspace themes as the select lists them: Mongster first, then the
/// rest by name.
pub(crate) fn sorted_themes() -> Vec<(&'static str, &'static str)> {
    let mut themes: Vec<_> = PALETTES
        .iter()
        .map(|&(id, label, _, _)| (id, label))
        .collect();
    themes.sort_by_key(|&(id, label)| (id != "mongster", label));
    themes
}

/// The workspace theme presets in a select: the current one's swatch
/// and name, opening the list.
fn workspace_themes(
    settings: &AppSettings,
    window: &Window,
    cx: &mut Context<AppShell>,
) -> AnyElement {
    let light = settings.theme == "light"
        || (settings.theme == "system"
            && matches!(
                window.appearance(),
                gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
            ));
    let (label, palette) = PALETTES
        .iter()
        .find(|&&(id, ..)| id == settings.workspace_theme)
        .or_else(|| PALETTES.first())
        .map(|&(_, label, dark, pale)| (label, if light { pale } else { dark }))
        .expect("at least one workspace theme");
    div()
        .id("mongster-workspace-theme")
        .role(Role::ComboBox)
        .aria_label("Workspace theme")
        .w(px(180.))
        .h(px(28.))
        .px(px(8.))
        .rounded_md()
        .border_1()
        .border_color(content(0.12))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(12.))
        .text_color(content(0.9))
        .cursor_pointer()
        .hover(|s| s.bg(content(0.05)))
        .child(swatch(palette.surface, palette.panel, palette.solid))
        .child(div().flex_1().truncate().child(label))
        .child(icon("chevron-down", 12.).text_color(content(0.5)))
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                this.open_theme_menu(event.position, window, cx)
            }),
        )
        .into_any_element()
}

/// The accent presets: Default (the theme's ink, with neutral buttons), then
/// six colours.
fn accents(settings: &AppSettings, cx: &mut Context<AppShell>) -> AnyElement {
    let colors: Vec<(gpui::Hsla, &'static str, Option<String>)> =
        std::iter::once((content(1.), "Default", None))
            .chain(
                ACCENTS
                    .iter()
                    .map(|&(c, label)| (rgb(c).into(), label, Some(format!("#{c:06x}")))),
            )
            .collect();
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .children(
            colors
                .into_iter()
                .enumerate()
                .map(|(index, (color, label, hex))| {
                    let selected = settings.accent.as_deref().map(str::to_lowercase)
                        == hex.as_deref().map(str::to_lowercase);
                    div()
                        .id(("mongster-accent", index))
                        .role(Role::RadioButton)
                        .aria_label(label)
                        .aria_selected(selected)
                        .tooltip(label_tooltip(label))
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .cursor_pointer()
                        .child(
                            div()
                                .size(px(14.))
                                .rounded_full()
                                .bg(color)
                                .when(selected, |d| d.border_2().border_color(content(0.8))),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let hex = hex.clone();
                            this.change_settings(|settings| settings.accent = hex, cx)
                        }))
                }),
        )
        .into_any_element()
}

/// A titled card that groups settings rows.
fn group(title: &'static str, rows: Vec<AnyElement>) -> AnyElement {
    div()
        .child(
            div()
                .pb(px(10.))
                .text_size(px(13.))
                .line_height(px(19.5))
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
                .children(rows),
        )
        .into_any_element()
}

/// A label and its description beside the control.
fn row(
    first: bool,
    label: &'static str,
    description: impl Into<SharedString>,
    control: AnyElement,
) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(px(24.))
        .px(px(16.))
        .py(px(14.))
        .when(!first, |d| d.border_t_1().border_color(content(0.05)))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(19.5))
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
                        .child(description.into()),
                ),
        )
        .child(div().flex_shrink_0().child(control))
        .into_any_element()
}

/// A segmented control: equal options in a hairline frame.
fn segmented(
    id: &'static str,
    value: &str,
    options: &[(&'static str, &'static str)],
    cx: &mut Context<AppShell>,
    change: fn(&mut AppSettings, &str),
) -> AnyElement {
    div()
        .id(SharedString::from(format!("mongster-segmented-{id}")))
        .role(Role::RadioGroup)
        .grid()
        .grid_cols(options.len() as u16)
        .gap(px(2.))
        .rounded_md()
        .border_1()
        .border_color(content(0.1))
        .p(px(2.))
        .text_size(px(12.))
        .line_height(px(16.))
        .children(options.iter().map(|&(option, text)| {
            let selected = value == option;
            div()
                .id(SharedString::from(format!(
                    "mongster-segmented-{id}-{option}"
                )))
                .role(Role::RadioButton)
                .aria_label(text)
                .aria_selected(selected)
                .flex()
                .justify_center()
                .whitespace_nowrap()
                .rounded(px(5.))
                .px(px(12.))
                .py_1()
                .cursor_pointer()
                .map(|d| {
                    if selected {
                        d.bg(content(0.1)).text_color(content(1.))
                    } else {
                        d.text_color(content(0.5))
                            .hover(|s| s.text_color(content(1.)))
                    }
                })
                .child(text)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_settings(|settings| change(settings, option), cx)
                }))
        }))
        .into_any_element()
}

/// Settings → Import: saved connections detected on this computer and a file picker.
pub(crate) fn import_page(
    found: &[(Source, Option<Found>)],
    note: Option<&str>,
    cx: &mut Context<AppShell>,
) -> AnyElement {
    let mut rows = Vec::new();
    for (index, (source, found)) in found.iter().enumerate() {
        let source = *source;
        let (description, control) = match found {
            Some(found) => (
                format!(
                    "{} {} found on this computer.",
                    found.count,
                    if found.count == 1 {
                        "connection"
                    } else {
                        "connections"
                    },
                ),
                modal::primary_button(
                    SharedString::from(format!("mongster-import-{index}")),
                    "Import",
                )
                .on_click(cx.listener(move |this, _, _, cx| this.import_from(source, cx)))
                .into_any_element(),
            ),
            None => (
                "Not found on this computer.".to_owned(),
                div().into_any_element(),
            ),
        };
        rows.push(row(index == 0, source.label(), description, control));
    }
    rows.push(row(
        false,
        "From a file",
        "A legacy connection settings file or a Compass file (Connections → Export).",
        modal::ghost_button("mongster-import-file", "Choose file…")
            .on_click(cx.listener(|this, _, _, cx| this.choose_import_file(cx)))
            .into_any_element(),
    ));
    let mut groups = vec![group("Connections", rows)];
    if let Some(note) = note {
        groups.push(
            div()
                .id("mongster-import-note")
                .rounded_xl()
                .border_1()
                .border_color(content(0.1))
                .px(px(16.))
                .py(px(12.))
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.7))
                .child(note.to_owned())
                .into_any_element(),
        );
    }
    frame(
        "Import",
        "Bring in legacy connections or connections saved in MongoDB Compass. Their files are only read. Passwords go to the system's keychain, or to the master password's vault, never into Mongster's file. Compass seals its passwords with its own key, so Mongster asks for them on the first connect.",
        groups,
    )
}

#[cfg(test)]
mod theme_tests {
    #[test]
    fn themes_list_mongster_first_then_by_name() {
        let themes = super::sorted_themes();
        assert_eq!(themes[0].0, "mongster");
        let names: Vec<_> = themes[1..].iter().map(|t| t.1).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }
}
