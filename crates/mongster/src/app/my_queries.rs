//! My Queries: every favorite query, of every collection, in one page, as
//! Compass lists them. A query runs on a connected server that holds its
//! database.
use crate::theme::*;
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, MouseButton, MouseDownEvent, div, prelude::*,
    px,
};

use super::collection_view::{SavedQuery, ago, forget_saved};
use super::shell::AppShell;
use crate::input::Input;
use gpui::Entity;

/// What My Queries sorts by, as Compass's Sort by offers.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Sort {
    #[default]
    Name,
    Database,
    Collection,
    Modified,
}

impl Sort {
    pub(crate) const ALL: [Sort; 4] =
        [Sort::Name, Sort::Database, Sort::Collection, Sort::Modified];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Sort::Name => "Name",
            Sort::Database => "Database",
            Sort::Collection => "Collection",
            Sort::Modified => "Last modified",
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Sort::Name => "name",
            Sort::Database => "database",
            Sort::Collection => "collection",
            Sort::Modified => "modified",
        }
    }
}

/// The bar over the cards: the search, the database and collection the
/// list is narrowed to, and its order.
pub(crate) struct Filters {
    pub search: Entity<Input>,
    pub database: Option<String>,
    pub collection: Option<String>,
    pub sort: Sort,
    pub ascending: bool,
}

/// Which of the bar's selects a menu belongs to.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Select {
    Database,
    Collection,
    Sort,
}

/// The queries the bar keeps, in its order.
fn narrowed(mut queries: Vec<SavedQuery>, filters: &Filters, search: &str) -> Vec<SavedQuery> {
    let search = search.trim().to_lowercase();
    queries.retain(|query| {
        filters
            .database
            .as_ref()
            .is_none_or(|db| *db == query.database)
            && filters
                .collection
                .as_ref()
                .is_none_or(|collection| *collection == query.collection)
            && (search.is_empty()
                || [
                    &query.name,
                    &query.label,
                    &query.database,
                    &query.collection,
                ]
                .iter()
                .any(|text| text.to_lowercase().contains(&search)))
    });
    let key = |query: &SavedQuery| match filters.sort {
        Sort::Name => (query.name.to_lowercase(), 0),
        Sort::Database => (query.database.to_lowercase(), 0),
        Sort::Collection => (query.collection.to_lowercase(), 0),
        Sort::Modified => (String::new(), query.saved_at),
    };
    queries.sort_by(|a, b| key(a).cmp(&key(b)).then(a.name.cmp(&b.name)));
    if !filters.ascending {
        queries.reverse();
    }
    queries
}

/// A select of the bar: its value and a caret; `enabled` false greys it.
fn select(
    id: &'static str,
    value: String,
    width: f32,
    enabled: bool,
    which: Select,
    cx: &mut Context<AppShell>,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(width))
        .h(px(32.))
        .px(px(10.))
        .rounded_md()
        .border_1()
        .border_color(content(0.12))
        .bg(content(0.03))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(13.))
        .map(|d| {
            if enabled {
                d.cursor_pointer()
                    .hover(|s| s.bg(content(0.06)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.open_queries_select(which, event.position, window, cx)
                        }),
                    )
            } else {
                d.opacity(0.5)
            }
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(content(0.8))
                .child(value),
        )
        .child(icon("caret-down", 10.).text_color(content(0.5)))
}

/// The bar over the cards.
fn toolbar(filters: &Filters, cx: &mut Context<AppShell>) -> impl IntoElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .w(px(280.))
                .h(px(32.))
                .px(px(10.))
                .rounded_md()
                .border_1()
                .border_color(content(0.12))
                .bg(content(0.03))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(icon("search", 13.).text_color(content(0.4)))
                .child(div().flex_1().min_w_0().child(filters.search.clone())),
        )
        .child(select(
            "mongster-queries-database",
            filters
                .database
                .clone()
                .unwrap_or_else(|| "All databases".into()),
            180.,
            true,
            Select::Database,
            cx,
        ))
        .child(select(
            "mongster-queries-collection",
            filters
                .collection
                .clone()
                .unwrap_or_else(|| "All collections".into()),
            180.,
            filters.database.is_some(),
            Select::Collection,
            cx,
        ))
        .child(div().flex_1())
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(content(0.7))
                .child("Sort by"),
        )
        .child(select(
            "mongster-queries-sort",
            filters.sort.label().into(),
            150.,
            true,
            Select::Sort,
            cx,
        ))
        .child(
            div()
                .id("mongster-queries-direction")
                .size(px(32.))
                .rounded_md()
                .border_1()
                .border_color(content(0.12))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(content(0.06)))
                .tooltip(label_tooltip(if filters.ascending {
                    "Ascending"
                } else {
                    "Descending"
                }))
                .child(
                    icon(
                        if filters.ascending {
                            "arrow-up"
                        } else {
                            "arrow-down"
                        },
                        14.,
                    )
                    .text_color(content(0.7)),
                )
                .on_click(cx.listener(|this, _, _, cx| this.flip_queries_order(cx))),
        )
}

/// The page: the bar, then a card per query it keeps, or what to do to
/// fill it.
pub(crate) fn page(
    queries: Vec<SavedQuery>,
    filters: &Filters,
    note: Option<String>,
    cx: &mut Context<AppShell>,
) -> AnyElement {
    let any = !queries.is_empty();
    let search = filters.search.read(cx).content.to_string();
    let queries = narrowed(queries, filters, &search);
    let cards: Vec<AnyElement> = queries.into_iter().map(|query| card(query, cx)).collect();
    let body = if any && cards.is_empty() {
        div()
            .pt(px(48.))
            .flex()
            .justify_center()
            .text_size(px(13.))
            .text_color(content(0.55))
            .child("No saved query matches.")
            .into_any_element()
    } else if cards.is_empty() {
        div()
            .pt(px(64.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .child(icon("braces", 32.).text_color(content(0.3)))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.75))
                    .child("Your saved queries will appear here."),
            )
            .child(
                div()
                    .max_w(px(360.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.5))
                    .child(
                        "Open a collection's Queries panel from the clock in its query bar, and star a recent query to keep it.",
                    ),
            )
            .into_any_element()
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(cards)
            .into_any_element()
    };
    div()
        .id("mongster-my-queries")
        .size_full()
        .overflow_y_scroll()
        .px(px(32.))
        .py(px(28.))
        .flex()
        .justify_center()
        .child(
            div()
                .w_full()
                .max_w(px(1000.))
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(content(1.))
                                .child("My Queries"),
                        )
                        .child(div().text_size(px(13.)).text_color(content(0.5)).child(
                            "Your favorite queries, from every collection. Click one to run it.",
                        )),
                )
                .when(any, |d| d.child(toolbar(filters, cx)))
                .children(note.map(|note| {
                    div()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(content(0.12))
                        .bg(content(0.04))
                        .px(px(12.))
                        .py(px(9.))
                        .text_size(px(12.))
                        .text_color(content(0.75))
                        .child(note)
                }))
                .child(body),
        )
        .into_any_element()
}

/// One query: its name, where it runs, the query, and how old it is.
fn card(query: SavedQuery, cx: &mut Context<AppShell>) -> AnyElement {
    let id = format!("{}.{}-{}", query.database, query.collection, query.index);
    let (run, copy, remove) = (query.clone(), query.label.clone(), query.clone());
    let action = |id: String, glyph: &'static str, tip: &'static str| {
        div()
            .id(gpui::SharedString::from(id))
            .flex_shrink_0()
            .size(px(26.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .opacity(0.)
            .group_hover("mongster-saved-query", |s| s.opacity(1.))
            .hover(|s| s.bg(content(0.1)))
            .tooltip(label_tooltip(tip))
            .child(icon(glyph, 14.).text_color(content(0.6)))
    };
    div()
        .id(gpui::SharedString::from(format!(
            "mongster-saved-query-{id}"
        )))
        .group("mongster-saved-query")
        .rounded(px(10.))
        .border_1()
        .border_color(content(0.1))
        .bg(content(0.03))
        .px(px(16.))
        .py(px(12.))
        .flex()
        .items_center()
        .gap(px(12.))
        .cursor_pointer()
        .hover(|s| s.bg(content(0.06)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.run_saved_query(run.clone(), event.position, window, cx)
            }),
        )
        .child(icon("star", 16.).text_color(content(0.45)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(content(0.95))
                                .child(query.name.clone()),
                        )
                        .child(tag(format!("{}.{}", query.database, query.collection)))
                        .child(tag(if query.classic { "Classic" } else { "Compass" }.into())),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(crate::fonts::mono())
                        .text_size(px(12.))
                        .text_color(content(0.6))
                        .child(query.label.clone()),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(11.))
                .text_color(content(0.45))
                .child(ago(query.saved_at)),
        )
        .child(
            action(
                format!("mongster-saved-copy-{id}"),
                "response-copy",
                "Copy query",
            )
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
            }),
        )
        .child(
            action(
                format!("mongster-saved-delete-{id}"),
                "trash",
                "Remove from favorites",
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    forget_saved(&remove, cx);
                    cx.notify();
                }),
            ),
        )
        .into_any_element()
}

/// A small label beside the name.
fn tag(text: String) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(4.))
        .bg(content(0.07))
        .text_size(px(11.))
        .text_color(content(0.6))
        .child(text)
}
