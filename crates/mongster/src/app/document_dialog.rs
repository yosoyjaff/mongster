//! Mongster's document dialog: Edit Document, View Document and Insert
//! Document. The document sits in the code editor, written the way
//! the shell prints it, and Save reads it back with the shell's syntax.
use crate::input::{Changed, Input, Submitted};
use crate::modal;
use crate::theme::*;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, Focusable, Render, Role, Subscription, Window,
    div, prelude::*, px, rgb,
};
use mongodb::bson::{Bson, Document};

use super::bson_view;
use super::find::{self, CloseFind, Find, FindPrevious};

const ERROR: u32 = 0xE06C75;
const VALID: u32 = 0x10B981;
/// How the error over unfilled required fields begins.
const REQUIRED: &str = "Fill in the required fields: ";
/// The code editor's line height, and the space around its text.
const EDITOR_LINE: f32 = 20.;
const EDITOR_PADDING: f32 = 24.;
const EDITOR_MIN: f32 = 120.;
/// What the dialog holds besides the editor (title, buttons, an error and
/// the margin to the window's edges), kept free when the editor grows.
const DIALOG_CHROME: f32 = 220.;

/// What the dialog is for.
#[derive(Clone)]
pub(crate) enum Purpose {
    /// Editing the document with this `_id`.
    Edit(Bson),
    View,
    Insert,
    /// The server's plan for a query, from Compass's Explain.
    Explain,
}

pub(crate) enum DocumentEvent {
    /// Replace the document with this `_id` by the edited one.
    Save(Bson, Document),
    Insert(Document),
    Dismiss,
}

impl EventEmitter<DocumentEvent> for DocumentDialog {}

pub(crate) struct DocumentDialog {
    purpose: Purpose,
    /// Where the document lives, for the title: `database.collection`.
    namespace: String,
    editor: Entity<Input>,
    error: Option<String>,
    /// The fields an insert asks for, by dotted path; empty without a
    /// template.
    required: Vec<String>,
    /// The All fields required check under the editor.
    require_all: bool,
    /// The required fields the last check found unfilled. Set by a save,
    /// then kept up to date while typing, so the marks clear as each field
    /// is filled.
    unfilled: Option<Vec<String>>,
    /// Bumped on every edit, so a slow analysis never paints over a newer
    /// one.
    analysis_generation: u64,
    /// Set when Validate found nothing wrong, until the next edit.
    valid: bool,
    /// Ctrl+F's bar, while it is open, and what it found.
    find: Option<Entity<Input>>,
    find_matches: Vec<std::ops::Range<usize>>,
    find_index: Option<usize>,
    _find_subscriptions: Vec<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl DocumentDialog {
    /// Opens on `document`, or on an empty one to insert.
    pub(crate) fn new(
        purpose: Purpose,
        namespace: String,
        document: Option<&Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = match document {
            Some(document) => bson_view::shell_value(&Bson::Document(document.clone())),
            None => "{\n    \n}".to_owned(),
        };
        let read_only = matches!(purpose, Purpose::View | Purpose::Explain);
        let editor = cx.new(|cx| {
            let mut input = Input::editor(cx);
            // The shell's syntax is JavaScript's.
            input.set_editor_path("document.js".to_owned());
            input.set_text(text, cx);
            input.set_read_only(read_only);
            input
        });
        window.focus(&editor.focus_handle(cx), cx);
        // The editor's submit (Ctrl/⌘+Enter) saves; an edit colours the
        // text again and follows up the required fields.
        let subscriptions = vec![
            cx.subscribe(&editor, |this, _, _: &Submitted, cx| this.save(cx)),
            cx.subscribe(&editor, |this, _, _: &Changed, cx| {
                this.valid = false;
                if this.find.is_some() {
                    this.refresh_find(false, cx);
                }
                if this.unfilled.is_some() {
                    this.check_required(cx);
                }
                this.analyze(cx);
            }),
        ];
        let mut dialog = Self {
            purpose,
            namespace,
            editor,
            error: None,
            required: Vec::new(),
            require_all: true,
            unfilled: None,
            analysis_generation: 0,
            valid: false,
            find: None,
            find_matches: Vec::new(),
            find_index: None,
            _find_subscriptions: Vec::new(),
            _subscriptions: subscriptions,
        };
        dialog.analyze(cx);
        dialog
    }

    /// An insert that starts from a blank template, asking for its fields.
    pub(crate) fn set_required(&mut self, required: Vec<String>, cx: &mut Context<Self>) {
        self.required = required;
        cx.notify();
    }

    /// The required fields the editor's document leaves unfilled, or None
    /// while it does not read as a document.
    fn find_unfilled(&self, cx: &App) -> Option<Vec<String>> {
        let document = bson_view::parse_object(&self.editor.read(cx).content).ok()?;
        Some(
            self.required
                .iter()
                .filter(|path| {
                    let path: Vec<String> = path.split('.').map(str::to_owned).collect();
                    bson_view::unfilled(bson_view::value_at(&document, &path))
                })
                .cloned()
                .collect(),
        )
    }

    /// Checks the required fields again, keeping the last answer while the
    /// text does not read as a document.
    fn check_required(&mut self, cx: &mut Context<Self>) {
        if let Some(unfilled) = self.find_unfilled(cx) {
            if unfilled.is_empty()
                && self
                    .error
                    .as_deref()
                    .is_some_and(|e| e.starts_with(REQUIRED))
            {
                self.error = None;
            }
            self.unfilled = Some(unfilled);
            cx.notify();
        }
    }

    /// Colours the document with the editor's JavaScript analysis, and marks
    /// each unfilled required field in red.
    fn analyze(&mut self, cx: &mut Context<Self>) {
        self.analysis_generation += 1;
        let generation = self.analysis_generation;
        let text = self.editor.read(cx).content.to_string();
        let marks = self.marks(&text);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            // Typing fast analyses only the text it settles on.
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
                if this.analysis_generation != generation {
                    return;
                }
                let mut analysis = analysis;
                analysis.diagnostics.extend(marks);
                this.editor
                    .update(cx, |editor, cx| editor.set_editor_analysis(analysis, cx));
            });
        })
        .detach();
    }

    /// A red mark on each unfilled required field: on its line, or, when
    /// the field is gone, on the nearest object that should hold it.
    fn marks(&self, text: &str) -> Vec<crate::editor_analysis::Diagnostic> {
        let Some(unfilled) = self.unfilled.as_ref().filter(|_| self.require_all) else {
            return Vec::new();
        };
        let positions = bson_view::key_positions(text);
        let first_line = text.find('\n').unwrap_or(text.len());
        unfilled
            .iter()
            .map(|path| {
                let (from, to, message) = match positions.get(path) {
                    Some(&(from, to)) => (from, to, format!("{path} is required")),
                    None => {
                        let mut parent = path.as_str();
                        let mut found = None;
                        while let Some((head, _)) = parent.rsplit_once('.') {
                            parent = head;
                            if let Some(&range) = positions.get(parent) {
                                found = Some(range);
                                break;
                            }
                        }
                        let (from, to) = found.unwrap_or((0, first_line));
                        (from, to, format!("{path} is required and missing"))
                    }
                };
                crate::editor_analysis::Diagnostic {
                    from,
                    to: to.max(from + 1).min(text.len()),
                    severity: "error".to_owned(),
                    message,
                }
            })
            .collect()
    }

    fn toggle_required(&mut self, cx: &mut Context<Self>) {
        self.require_all = !self.require_all;
        if !self.require_all
            && self
                .error
                .as_deref()
                .is_some_and(|error| error.starts_with(REQUIRED))
        {
            self.error = None;
        }
        self.analyze(cx);
        cx.notify();
    }

    /// The document as it would be written, after every check a save
    /// makes: it reads, keeps its `_id` and fills the required fields.
    /// Otherwise the error says why, and None.
    fn checked(&mut self, cx: &mut Context<Self>) -> Option<Document> {
        self.valid = false;
        let document = match bson_view::parse_object(&self.editor.read(cx).content) {
            Ok(document) => document,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return None;
            }
        };
        if let Purpose::Edit(id) = &self.purpose
            && document.get("_id").is_some_and(|new| new != id)
        {
            // The `_id` is what finds the document; changing it would write
            // a different one.
            self.error = Some("The _id of a document cannot be changed.".to_owned());
            cx.notify();
            return None;
        }
        if matches!(self.purpose, Purpose::Insert) && self.require_all && !self.required.is_empty()
        {
            self.check_required(cx);
            let unfilled = self.unfilled.clone().unwrap_or_default();
            if !unfilled.is_empty() {
                let mut names = unfilled
                    .iter()
                    .take(6)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                if unfilled.len() > 6 {
                    names.push_str(&format!(" and {} more", unfilled.len() - 6));
                }
                self.error = Some(format!("{REQUIRED}{names}"));
                self.analyze(cx);
                cx.notify();
                return None;
            }
        }
        self.error = None;
        cx.notify();
        Some(document)
    }

    /// Mongster's Validate: every check a save makes, without saving.
    fn validate(&mut self, cx: &mut Context<Self>) {
        if self.checked(cx).is_some() {
            self.valid = true;
            cx.notify();
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        match self.purpose.clone() {
            Purpose::View | Purpose::Explain => cx.emit(DocumentEvent::Dismiss),
            Purpose::Edit(id) => {
                if let Some(document) = self.checked(cx) {
                    cx.emit(DocumentEvent::Save(id, document));
                }
            }
            Purpose::Insert => {
                if let Some(document) = self.checked(cx) {
                    cx.emit(DocumentEvent::Insert(document));
                }
            }
        }
    }

    /// Ctrl+F: opens the find bar on the selected text, or focuses it.
    fn open_find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        let field = match &self.find {
            Some(field) => field.clone(),
            None => {
                let field = find::field(cx);
                let selected = {
                    let editor = self.editor.read(cx);
                    editor.content[editor.selection_range()].to_owned()
                };
                if !selected.is_empty() && !selected.contains('\n') {
                    field.update(cx, |field, cx| field.set_text(selected, cx));
                }
                self._find_subscriptions = vec![
                    cx.subscribe(&field, |this, _, _: &Changed, cx| {
                        this.refresh_find(true, cx)
                    }),
                    cx.subscribe(&field, |this, _, _: &Submitted, cx| {
                        this.step_find(false, cx)
                    }),
                ];
                self.find = Some(field.clone());
                self.refresh_find(true, cx);
                field
            }
        };
        window.focus(&field.focus_handle(cx), cx);
        cx.notify();
    }

    /// Finds the field's text in the document again; `jump` selects the
    /// first match from the cursor on.
    fn refresh_find(&mut self, jump: bool, cx: &mut Context<Self>) {
        let Some(field) = &self.find else {
            return;
        };
        let query = field.read(cx).content.to_string();
        let (text, cursor) = {
            let editor = self.editor.read(cx);
            (editor.content.to_string(), editor.selection_range().start)
        };
        self.find_matches = find::find_all(&text, &query);
        self.find_index = (!self.find_matches.is_empty()).then(|| {
            self.find_matches
                .iter()
                .position(|m| m.start >= cursor)
                .unwrap_or(0)
        });
        let ranges = self.find_matches.clone();
        let selected = self.find_index.filter(|_| jump).map(|i| ranges[i].clone());
        self.editor.update(cx, |editor, cx| {
            editor.set_search_matches(ranges, cx);
            if let Some(range) = selected {
                editor.select_range(range, cx);
            }
        });
        cx.notify();
    }

    fn step_find(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let count = self.find_matches.len();
        let Some(index) = self.find_index.filter(|_| count > 0) else {
            return;
        };
        let index = if backwards {
            (index + count - 1) % count
        } else {
            (index + 1) % count
        };
        self.find_index = Some(index);
        let range = self.find_matches[index].clone();
        self.editor
            .update(cx, |editor, cx| editor.select_range(range, cx));
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_none() {
            cx.propagate();
            return;
        }
        self._find_subscriptions.clear();
        self.find_matches.clear();
        self.find_index = None;
        self.editor
            .update(cx, |editor, cx| editor.set_search_matches(Vec::new(), cx));
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
    }

    /// Shows an error the server returned for the save.
    pub(crate) fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }
}

impl Render for DocumentDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // As in Compass, the editor grows with the document until the
        // dialog fills the window, then scrolls.
        let lines = self.editor.read(cx).content.lines().count().max(1) as f32;
        let room = (f32::from(window.viewport_size().height) - DIALOG_CHROME).max(EDITOR_MIN);
        let editor_height = (lines * EDITOR_LINE + EDITOR_PADDING).clamp(EDITOR_MIN, room);
        let (title, action) = match self.purpose {
            Purpose::Edit(_) => ("Edit Document", Some("Save")),
            Purpose::View => ("View Document", None),
            Purpose::Explain => ("Explain Plan", None),
            Purpose::Insert if !self.required.is_empty() => {
                ("Insert from Template", Some("Insert"))
            }
            Purpose::Insert => ("Insert Document", Some("Insert")),
        };
        let find_bar = self.find.as_ref().map(|field| {
            let searched = !field.read(cx).content.is_empty();
            find::bar(
                field,
                self.find_index,
                self.find_matches.len(),
                searched,
                cx,
                |this: &mut Self, backwards, cx| this.step_find(backwards, cx),
                |this: &mut Self, window, cx| this.close_find(window, cx),
            )
        });
        modal::card()
            .w(px(680.))
            .key_context(find::DOCUMENT_CONTEXT)
            .on_action(cx.listener(Self::open_find))
            .on_action(cx.listener(|this, _: &FindPrevious, _, cx| this.step_find(true, cx)))
            .on_action(cx.listener(|this, _: &CloseFind, window, cx| this.close_find(window, cx)))
            .child(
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
                                    .child(self.namespace.clone()),
                            ),
                    )
                    .children(find_bar)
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
                    .when(!self.required.is_empty(), |d| {
                        let on = self.require_all;
                        d.child(
                            div()
                                .id("mongster-insert-required")
                                .role(Role::CheckBox)
                                .aria_label("All fields required")
                                .aria_selected(on)
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .text_color(content(0.75))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_required(cx)))
                                .child(
                                    div()
                                        .size(px(14.))
                                        .flex_shrink_0()
                                        .rounded(px(4.))
                                        .border_1()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .map(|d| {
                                            if on {
                                                d.border_color(accent_color()).bg(accent_color())
                                            } else {
                                                d.border_color(content(0.3))
                                            }
                                        })
                                        .when(on, |d| {
                                            d.child(
                                                icon("check", 10.).text_color(background_base()),
                                            )
                                        }),
                                )
                                .child("All fields required")
                                .child(
                                    div()
                                        .text_color(content(0.4))
                                        .child(format!("{} fields", self.required.len())),
                                ),
                        )
                    })
                    .when(self.valid, |d| {
                        d.child(
                            div()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(VALID).opacity(0.35))
                                .bg(rgb(VALID).opacity(0.08))
                                .px(px(10.))
                                .py(px(8.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .text_color(rgb(VALID))
                                .child(icon("check", 12.).text_color(rgb(VALID)))
                                .child("The document is valid."),
                        )
                    })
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
                            .when(action.is_some(), |d| {
                                d.child(
                                    modal::ghost_button("mongster-document-validate", "Validate")
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| this.validate(cx))),
                                )
                                // Validate keeps to the left, away from Save.
                                .child(div().flex_1())
                            })
                            .child(
                                modal::ghost_button(
                                    "mongster-document-cancel",
                                    if action.is_some() { "Cancel" } else { "Close" },
                                )
                                .cursor_pointer()
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(DocumentEvent::Dismiss)),
                                ),
                            )
                            .when_some(action, |d, action| {
                                d.child(
                                    modal::primary_button("mongster-document-save", action)
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                                )
                            }),
                    ),
            )
    }
}

/// The editor's JavaScript colours for a document. Alone, `{ "a" : 1 }`
/// reads to JavaScript as a block with a stray `:`, so the analysis runs on
/// it in parentheses, as an object, and moves its ranges back. Its own
/// diagnostics are dropped: the dialog marks only what a save would refuse.
pub(crate) fn document_analysis(text: &str) -> crate::editor_analysis::Analysis {
    let wrapped = format!("({text})");
    let Ok(mut analysis) = crate::editor_analysis::analyze("document.js", &wrapped, None) else {
        return Default::default();
    };
    let back = |at: usize| at.saturating_sub(1).min(text.len());
    analysis.diagnostics.clear();
    analysis.changes.clear();
    analysis
        .tokens
        .retain(|token| token.from >= 1 && token.to <= text.len() + 1);
    for token in &mut analysis.tokens {
        token.from = back(token.from);
        token.to = back(token.to);
    }
    for fold in &mut analysis.folds {
        fold.from = back(fold.from);
        fold.to = back(fold.to);
    }
    analysis
}

/// The delete confirmation, in the dialog card.
pub(crate) fn delete_card(
    summary: String,
    on_cancel: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_delete: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    modal::card()
        .child(
            modal::card_body()
                .gap(px(8.))
                .child(modal::title("Delete Document"))
                .child(modal::body(format!(
                    "Delete the document {summary}? This cannot be undone."
                )))
                .child(
                    modal::actions()
                        .child(
                            modal::ghost_button("mongster-delete-cancel", "Cancel")
                                .cursor_pointer()
                                .on_click(on_cancel),
                        )
                        .child(
                            modal::danger_button("mongster-delete-confirm", "Delete")
                                .cursor_pointer()
                                .on_click(on_delete),
                        ),
                ),
        )
        .into_any_element()
}
