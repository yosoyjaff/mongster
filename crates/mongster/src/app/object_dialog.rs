//! Mongster's dialogs for what a database holds besides documents: an index
//! of a collection (Add Index, Edit Index) and a stored function (Add
//! Function, Edit Function), each in the code editor.
use crate::input::{Changed, Input, Submitted};
use crate::modal;
use crate::theme::*;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, Focusable, Render, Subscription, Window, div,
    prelude::*, px, rgb,
};
use mongodb::bson::{Bson, Document};

use super::bson_view;
use super::document_dialog::document_analysis;

const ERROR: u32 = 0xE06C75;

/// What the dialog edits.
#[derive(Clone)]
pub(crate) enum ObjectKind {
    /// An index of `collection`; `original` is the one being edited.
    Index {
        collection: String,
        original: Option<Document>,
    },
    /// A function in `system.js`; `original` is its name when editing.
    Function { original: Option<String> },
}

pub(crate) enum ObjectEvent {
    /// Create the index, or replace `original` with it.
    SaveIndex {
        collection: String,
        original: Option<Document>,
        spec: Document,
    },
    SaveFunction {
        original: Option<String>,
        name: String,
        code: String,
    },
    Dismiss,
}

impl EventEmitter<ObjectEvent> for ObjectDialog {}

pub(crate) struct ObjectDialog {
    kind: ObjectKind,
    /// The database, for the title.
    database: String,
    /// A function's name.
    name: Option<Entity<Input>>,
    editor: Entity<Input>,
    error: Option<String>,
    /// Set while the server works on a save.
    busy: bool,
    analysis_generation: u64,
    _subscriptions: Vec<Subscription>,
}

impl ObjectDialog {
    pub(crate) fn new(
        kind: ObjectKind,
        database: String,
        code: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = match &kind {
            ObjectKind::Index { original, .. } => {
                let spec = match original {
                    Some(original) => {
                        let mut spec = original.clone();
                        // The version and namespace are the server's own.
                        spec.remove("v");
                        spec.remove("ns");
                        spec
                    }
                    None => mongodb::bson::doc! { "key": {}, "name": "", "unique": false },
                };
                bson_view::shell_value(&Bson::Document(spec))
            }
            ObjectKind::Function { .. } => {
                code.unwrap_or_else(|| "function () {\n    \n}".to_owned())
            }
        };
        let name = match &kind {
            ObjectKind::Function { original } => {
                let original = original.clone().unwrap_or_default();
                Some(cx.new(|cx| {
                    let mut input = Input::field("Name", "Function name", content(0.35), cx);
                    input.set_text(original, cx);
                    input.set_undoable();
                    input
                }))
            }
            ObjectKind::Index { .. } => None,
        };
        let editor = cx.new(|cx| {
            let mut input = Input::editor(cx);
            input.set_editor_path("object.js".to_owned());
            input.set_text(text, cx);
            input
        });
        match &name {
            Some(name) if name.read(cx).content.is_empty() => {
                window.focus(&name.focus_handle(cx), cx)
            }
            _ => window.focus(&editor.focus_handle(cx), cx),
        }
        let mut subscriptions = vec![
            cx.subscribe(&editor, |this, _, _: &Submitted, cx| this.save(cx)),
            cx.subscribe(&editor, |this, _, _: &Changed, cx| this.analyze(cx)),
        ];
        if let Some(name) = &name {
            subscriptions.push(cx.subscribe(name, |this, _, _: &Submitted, cx| this.save(cx)));
        }
        let mut dialog = Self {
            kind,
            database,
            name,
            editor,
            error: None,
            busy: false,
            analysis_generation: 0,
            _subscriptions: subscriptions,
        };
        dialog.analyze(cx);
        dialog
    }

    /// Colours the code with the editor's JavaScript analysis.
    fn analyze(&mut self, cx: &mut Context<Self>) {
        self.analysis_generation += 1;
        let generation = self.analysis_generation;
        let text = self.editor.read(cx).content.to_string();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            executor.timer(std::time::Duration::from_millis(120)).await;
            if this
                .read_with(cx, |this, _| this.analysis_generation != generation)
                .unwrap_or(true)
            {
                return;
            }
            let analysis = executor
                .spawn(async move { document_analysis(&text) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.analysis_generation == generation {
                    this.editor
                        .update(cx, |editor, cx| editor.set_editor_analysis(analysis, cx));
                }
            });
        })
        .detach();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let text = self.editor.read(cx).content.to_string();
        let event = match &self.kind {
            ObjectKind::Index {
                collection,
                original,
            } => match index_spec(&text) {
                Ok(spec) => ObjectEvent::SaveIndex {
                    collection: collection.clone(),
                    original: original.clone(),
                    spec,
                },
                Err(error) => return self.fail(error, cx),
            },
            ObjectKind::Function { original } => {
                let name = self
                    .name
                    .as_ref()
                    .map(|name| name.read(cx).content.trim().to_owned())
                    .unwrap_or_default();
                if name.is_empty() {
                    return self.fail("The function needs a name.".to_owned(), cx);
                }
                if text.trim().is_empty() {
                    return self.fail("The function has no code.".to_owned(), cx);
                }
                ObjectEvent::SaveFunction {
                    original: original.clone(),
                    name,
                    code: text,
                }
            }
        };
        self.busy = true;
        self.error = None;
        cx.emit(event);
        cx.notify();
    }

    /// Shows why the save failed, the dialog's own check or the server's.
    pub(crate) fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(error);
        cx.notify();
    }
}

/// Reads an index spec: a `key` with at least one field, and a name, made
/// from the keys the way the shell makes it when none is given.
fn index_spec(text: &str) -> Result<Document, String> {
    let mut spec = bson_view::parse_object(text)?;
    let keys = match spec.get("key") {
        Some(Bson::Document(keys)) if !keys.is_empty() => keys.clone(),
        _ => {
            return Err(
                "The index needs its keys: { key: { field: 1 } }, 1 or -1 for each field."
                    .to_owned(),
            );
        }
    };
    if spec
        .get_str("name")
        .map_or(true, |name| name.trim().is_empty())
    {
        let name = keys
            .iter()
            .map(|(field, value)| {
                let direction = match value {
                    Bson::String(kind) => kind.clone(),
                    Bson::Double(n) => (*n as i64).to_string(),
                    other => bson_view::shell_value(other),
                };
                format!("{field}_{direction}")
            })
            .collect::<Vec<_>>()
            .join("_");
        spec.insert("name", name);
    }
    Ok(spec)
}

impl Render for ObjectDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, context) = match &self.kind {
            ObjectKind::Index {
                collection,
                original,
            } => (
                if original.is_some() {
                    "Edit Index"
                } else {
                    "Add Index"
                },
                format!("{}.{collection}", self.database),
            ),
            ObjectKind::Function { original } => (
                if original.is_some() {
                    "Edit Function"
                } else {
                    "Add Function"
                },
                self.database.clone(),
            ),
        };
        let hint = match &self.kind {
            ObjectKind::Index { original, .. } => {
                if original.is_some() {
                    "MongoDB cannot change an index: saving drops it and creates the edited one."
                } else {
                    "1 or -1 per field, or 'text', '2dsphere', 'hashed'. Options such as unique, \
                     sparse or expireAfterSeconds go beside key."
                }
            }
            ObjectKind::Function { .. } => {
                "Kept in system.js. Server-side JavaScript is deprecated since MongoDB 4.4."
            }
        };
        let lines = self.editor.read(cx).content.lines().count().max(1) as f32;
        let room = (f32::from(window.viewport_size().height) - 260.).max(120.);
        let editor_height = (lines * 20. + 24.).clamp(160., room);
        modal::card().w(px(640.)).child(
            modal::card_body()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .child(modal::title(title))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(content(0.45))
                                .child(context),
                        ),
                )
                .when_some(self.name.clone(), |d, name| {
                    d.child(
                        div()
                            .h(px(32.))
                            .px(px(10.))
                            .rounded_md()
                            .border_1()
                            .border_color(content(0.12))
                            .bg(content(0.04))
                            .flex()
                            .items_center()
                            .child(name),
                    )
                })
                .child(
                    div()
                        .h(px(editor_height))
                        .rounded_lg()
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.03))
                        .overflow_hidden()
                        .child(self.editor.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(content(0.45))
                        .child(hint),
                )
                .when_some(self.error.clone(), |d, error| {
                    d.child(
                        div()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(ERROR).opacity(0.35))
                            .bg(rgb(ERROR).opacity(0.08))
                            .px(px(10.))
                            .py(px(8.))
                            .text_size(px(12.))
                            .text_color(rgb(ERROR))
                            .child(error),
                    )
                })
                .child(
                    modal::actions()
                        .mt(px(4.))
                        .child(
                            modal::ghost_button("mongster-object-cancel", "Cancel")
                                .cursor_pointer()
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(ObjectEvent::Dismiss))),
                        )
                        .child(
                            modal::primary_button(
                                "mongster-object-save",
                                if self.busy { "Saving…" } else { "Save" },
                            )
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                        ),
                ),
        )
    }
}

/// A confirmation in the dialog card: Drop Index, Remove Function.
pub(crate) fn confirm_card(
    title: &'static str,
    body: String,
    action: &'static str,
    on_cancel: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    modal::card()
        .child(
            modal::card_body()
                .gap(px(8.))
                .child(modal::title(title))
                .child(modal::body(body))
                .child(
                    modal::actions()
                        .child(
                            modal::ghost_button("mongster-confirm-cancel", "Cancel")
                                .cursor_pointer()
                                .on_click(on_cancel),
                        )
                        .child(
                            modal::danger_button("mongster-confirm-action", action)
                                .cursor_pointer()
                                .on_click(on_confirm),
                        ),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::index_spec;

    #[test]
    fn names_an_index_from_its_keys() {
        let spec = index_spec("{ key: { status: 1, createdAt: -1 }, unique: true }").unwrap();
        assert_eq!(spec.get_str("name").unwrap(), "status_1_createdAt_-1");
        let spec = index_spec("{ key: { notes: 'text' }, name: 'search' }").unwrap();
        assert_eq!(spec.get_str("name").unwrap(), "search");
        assert!(index_spec("{ key: {} }").is_err());
    }
}
