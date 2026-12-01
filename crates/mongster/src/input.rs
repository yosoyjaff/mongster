// Native text-input plumbing adapted from GPUI's Apache-2.0 examples/input.rs.
// Copyright Zed Industries. See NOTICE for source and license.
use gpui::{
    App, AvailableSpace, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, GlobalElementId, Hsla, InspectorElementId, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, SharedString, Style,
    TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div, fill,
    point, prelude::*, px, relative, size,
};
use std::{borrow::Cow, ops::Range};
use unicode_segmentation::UnicodeSegmentation;

mod code;
mod context_menu;

const MAX_BYTES: usize = 64 * 1024;
const LINE_HEIGHT: f32 = 22.;
// Multiline fields start at two lines and scroll after reaching the maximum height.
const MIN_HEIGHT: f32 = LINE_HEIGHT * 2.;
const MAX_HEIGHT: f32 = 140.;
const FONT_SIZE: f32 = 14.;
actions!(
    mongster_input,
    [
        FoldCode,
        UnfoldCode,
        FoldAll,
        UnfoldAll,
        Complete,
        DismissCompletion,
        Undo,
        Redo,
        Indent,
        Outdent,
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DocumentStart,
        DocumentEnd,
        SelectDocumentStart,
        SelectDocumentEnd,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteToHome,
        DeleteToEnd,
        Paste,
        Cut,
        Copy,
        Newline,
        Submit,
        AcceptFieldCompletion,
        SubmitSecondary,
        Up,
        Down
    ]
);
pub struct Submitted;
/// Cmd/Ctrl+Enter in a field that handles it separately from Enter.
pub struct AlternateSubmitted;
pub struct Changed;
/// An edit the code editor refused: it would pass the file or line limit.
pub struct Rejected;

pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some("MongsterInput")),
        KeyBinding::new("delete", Delete, Some("MongsterInput")),
        KeyBinding::new("left", Left, Some("MongsterInput")),
        KeyBinding::new("right", Right, Some("MongsterInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("MongsterInput")),
        KeyBinding::new("shift-right", SelectRight, Some("MongsterInput")),
        KeyBinding::new("up", Up, Some("MongsterInput")),
        KeyBinding::new("down", Down, Some("MongsterInput")),
        KeyBinding::new("shift-up", SelectUp, Some("MongsterInput")),
        KeyBinding::new("shift-down", SelectDown, Some("MongsterInput")),
        KeyBinding::new("home", Home, Some("MongsterInput")),
        KeyBinding::new("end", End, Some("MongsterInput")),
        KeyBinding::new("shift-home", SelectHome, Some("MongsterInput")),
        KeyBinding::new("shift-end", SelectEnd, Some("MongsterInput")),
        KeyBinding::new("shift-enter", Newline, Some("MongsterInput")),
        KeyBinding::new("enter", Submit, Some("MongsterInput")),
    ]);
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    cx.bind_keys([
        KeyBinding::new(&format!("{modifier}-z"), Undo, Some("CodeEditor")),
        KeyBinding::new(&format!("{modifier}-shift-z"), Redo, Some("CodeEditor")),
        // Plain fields that opt into undo; the rest pass the keys on.
        KeyBinding::new(&format!("{modifier}-z"), Undo, Some("MongsterInput")),
        KeyBinding::new(&format!("{modifier}-shift-z"), Redo, Some("MongsterInput")),
        KeyBinding::new("ctrl-space", Complete, Some("CodeEditor")),
        KeyBinding::new("cmd-alt-[", FoldCode, Some("CodeEditor")),
        KeyBinding::new("cmd-alt-]", UnfoldCode, Some("CodeEditor")),
        KeyBinding::new("ctrl-shift-[", FoldCode, Some("CodeEditor")),
        KeyBinding::new("ctrl-shift-]", UnfoldCode, Some("CodeEditor")),
        KeyBinding::new("cmd-alt-shift-[", FoldAll, Some("CodeEditor")),
        KeyBinding::new("cmd-alt-shift-]", UnfoldAll, Some("CodeEditor")),
        KeyBinding::new("escape", DismissCompletion, Some("CodeEditor")),
        KeyBinding::new("tab", Indent, Some("CodeEditor")),
        // Tab takes a plain field's completion; with none open it moves
        // focus on, as before.
        KeyBinding::new("tab", AcceptFieldCompletion, Some("MongsterInput")),
        KeyBinding::new("shift-tab", Outdent, Some("CodeEditor")),
    ]);
    cx.bind_keys([
        KeyBinding::new(&format!("{modifier}-a"), SelectAll, Some("MongsterInput")),
        KeyBinding::new(&format!("{modifier}-c"), Copy, Some("MongsterInput")),
        KeyBinding::new(&format!("{modifier}-v"), Paste, Some("MongsterInput")),
        KeyBinding::new(&format!("{modifier}-x"), Cut, Some("MongsterInput")),
        KeyBinding::new(
            &format!("{modifier}-enter"),
            SubmitSecondary,
            Some("MongsterInput"),
        ),
    ]);
    // Redo is also Ctrl+Y on Linux and Windows.
    if !cfg!(target_os = "macos") {
        cx.bind_keys([KeyBinding::new("ctrl-y", Redo, Some("MongsterInput"))]);
    }
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("cmd-left", Home, Some("MongsterInput")),
            KeyBinding::new("cmd-right", End, Some("MongsterInput")),
            KeyBinding::new("cmd-shift-left", SelectHome, Some("MongsterInput")),
            KeyBinding::new("cmd-shift-right", SelectEnd, Some("MongsterInput")),
            KeyBinding::new("cmd-up", DocumentStart, Some("MongsterInput")),
            KeyBinding::new("cmd-down", DocumentEnd, Some("MongsterInput")),
            KeyBinding::new("cmd-shift-up", SelectDocumentStart, Some("MongsterInput")),
            KeyBinding::new("cmd-shift-down", SelectDocumentEnd, Some("MongsterInput")),
            KeyBinding::new("cmd-backspace", DeleteToHome, Some("MongsterInput")),
            KeyBinding::new("cmd-delete", DeleteToEnd, Some("MongsterInput")),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("ctrl-home", DocumentStart, Some("MongsterInput")),
            KeyBinding::new("ctrl-end", DocumentEnd, Some("MongsterInput")),
            KeyBinding::new(
                "ctrl-shift-home",
                SelectDocumentStart,
                Some("MongsterInput"),
            ),
            KeyBinding::new("ctrl-shift-end", SelectDocumentEnd, Some("MongsterInput")),
        ]);
    }
    let word_modifier = if cfg!(target_os = "macos") {
        "alt"
    } else {
        "ctrl"
    };
    cx.bind_keys([
        KeyBinding::new(
            &format!("{word_modifier}-left"),
            WordLeft,
            Some("MongsterInput"),
        ),
        KeyBinding::new(
            &format!("{word_modifier}-right"),
            WordRight,
            Some("MongsterInput"),
        ),
        KeyBinding::new(
            &format!("{word_modifier}-shift-left"),
            SelectWordLeft,
            Some("MongsterInput"),
        ),
        KeyBinding::new(
            &format!("{word_modifier}-shift-right"),
            SelectWordRight,
            Some("MongsterInput"),
        ),
        KeyBinding::new(
            &format!("{word_modifier}-backspace"),
            DeleteWordLeft,
            Some("MongsterInput"),
        ),
        KeyBinding::new(
            &format!("{word_modifier}-delete"),
            DeleteWordRight,
            Some("MongsterInput"),
        ),
    ]);
}

/// Colours a field's text: the ranges of `content` and the ink each takes.
pub(crate) type Highlighter = fn(&str) -> Vec<(Range<usize>, Hsla)>;

/// Suggests completions for a plain field from its text and cursor, such as
/// Mongster's collections, methods, fields and operators.
pub(crate) type Completer =
    std::rc::Rc<dyn Fn(&str, usize) -> Vec<crate::editor_analysis::Completion>>;

/// A plain field's open completions and what they were computed for.
#[derive(Default)]
pub(crate) struct FieldCompletion {
    completer: Option<Completer>,
    options: Vec<crate::editor_analysis::Completion>,
    index: usize,
    /// The text and cursor the options belong to.
    key: Option<(SharedString, usize)>,
}

/// A plain field's undo and redo stacks: the text and selection before
/// each edit.
#[derive(Default)]
pub(crate) struct FieldHistory {
    undo: Vec<(SharedString, Range<usize>)>,
    redo: Vec<(SharedString, Range<usize>)>,
}

pub struct Input {
    context_menu: Option<context_menu::EditingMenu>,
    code: Option<code::Code>,
    /// Syntax colours for a one-line field, such as Mongster's query line.
    highlighter: Option<Highlighter>,
    /// Undo and redo for a plain field that opts in; the code editor keeps
    /// its own in `code`.
    field_history: Option<FieldHistory>,
    /// Completions for a plain field; the code editor keeps its own.
    field_completion: FieldCompletion,
    focus: FocusHandle,
    height: f32,
    single_line: bool,
    read_only: bool,
    secret: bool,
    /// A password field shows its text while its eye button is on.
    revealed: bool,
    max_chars: Option<usize>,
    centered: bool,
    placeholder: SharedString,
    placeholder_alpha: Option<f32>,
    label: SharedString,
    font_size: f32,
    line_height: f32,
    min_height: f32,
    max_height: f32,
    /// A textarea that takes Enter as a newline and submits on Cmd/Ctrl+Enter.
    secondary_submit: bool,
    /// Emit [`AlternateSubmitted`] on Cmd/Ctrl+Enter instead of ignoring it.
    alternate_submit: bool,
    pub content: SharedString,
    selection: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    lines: Vec<WrappedLine>,
    bounds: Option<Bounds<Pixels>>,
    scroll_x: Pixels,
    scroll_y: Pixels,
    manual_scroll: bool,
    reveal_in_parent: bool,
    reveal_pending: bool,
    selecting: bool,
    drag_position: Option<Point<Pixels>>,
    autoscroll: Option<gpui::Task<()>>,
}
impl EventEmitter<Submitted> for Input {}
impl EventEmitter<AlternateSubmitted> for Input {}
impl EventEmitter<Changed> for Input {}
impl EventEmitter<Rejected> for Input {}
impl Focusable for Input {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Input {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            context_menu: None,
            code: None,
            highlighter: None,
            field_history: None,
            field_completion: FieldCompletion::default(),
            focus: cx.focus_handle(),
            height: MIN_HEIGHT,
            single_line: false,
            read_only: false,
            secret: false,
            revealed: false,
            max_chars: None,
            centered: false,
            placeholder: "".into(),
            placeholder_alpha: None,
            label: "Text input".into(),
            font_size: FONT_SIZE,
            line_height: LINE_HEIGHT,
            min_height: MIN_HEIGHT,
            max_height: MAX_HEIGHT,
            secondary_submit: false,
            alternate_submit: false,
            content: "".into(),
            selection: 0..0,
            reversed: false,
            marked: None,
            lines: Vec::new(),
            bounds: None,
            scroll_x: px(0.),
            scroll_y: px(0.),
            manual_scroll: false,
            reveal_in_parent: false,
            reveal_pending: false,
            selecting: false,
            drag_position: None,
            autoscroll: None,
        }
    }
    fn display_text(&self) -> SharedString {
        if self.content.is_empty() {
            self.placeholder.clone()
        } else if self.masked() {
            // Keep byte offsets aligned with the native selection handler.
            "*".repeat(self.content.len()).into()
        } else {
            self.content.clone()
        }
    }

    pub fn search(cx: &mut Context<Self>) -> Self {
        let mut input = Self::new(cx);
        input.height = 20.;
        input.single_line = true;
        input.placeholder = "Search".into();
        input.label = "Search sessions".into();
        input
    }
    /// A one-line field inside a popover, such as a picker's search box.
    /// Only `placeholder_color`'s alpha is kept; its ink follows the theme.
    pub fn field(
        label: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        placeholder_color: Hsla,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut input = Self::search(cx);
        input.label = label.into();
        input.placeholder = placeholder.into();
        input.placeholder_alpha = Some(placeholder_color.a);
        // Picker search fields are `text-[13px]`.
        input.font_size = 13.;
        input
    }
    /// Gives a plain field completions, offered as the text changes and
    /// taken with Enter, stepped with the arrows and closed with Escape.
    pub(crate) fn set_completer(&mut self, completer: Completer) {
        self.field_completion.completer = Some(completer);
    }

    /// Computes a plain field's completions when its text changes; moving
    /// the cursor alone closes them. Only a focused field offers any.
    fn refresh_field_completions(&mut self, window: &Window) {
        let Some(completer) = self.field_completion.completer.clone() else {
            return;
        };
        let at = self.cursor();
        let key = (self.content.clone(), at);
        let completion = &mut self.field_completion;
        if completion.key.as_ref() == Some(&key) {
            return;
        }
        let typed = completion
            .key
            .as_ref()
            .is_some_and(|(content, _)| *content != key.0);
        completion.options = if typed
            && self.focus.is_focused(window)
            && self.selection.is_empty()
            && self.marked.is_none()
        {
            completer(&self.content, at)
        } else {
            Vec::new()
        };
        completion.index = 0;
        completion.key = Some(key);
    }

    /// Whether a plain field's completions are open for what is on screen.
    fn field_completions_open(&self) -> bool {
        !self.field_completion.options.is_empty()
            && self.field_completion.key.as_ref() == Some(&(self.content.clone(), self.cursor()))
    }

    pub(super) fn field_completion_step(
        &mut self,
        backwards: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.field_completions_open() {
            return false;
        }
        let count = self.field_completion.options.len();
        self.field_completion.index =
            (self.field_completion.index + if backwards { count - 1 } else { 1 }) % count;
        cx.notify();
        true
    }

    pub(super) fn accept_field_completion(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.field_completions_open() || self.read_only {
            return false;
        }
        let Some(option) = self
            .field_completion
            .options
            .get(self.field_completion.index)
            .cloned()
        else {
            return false;
        };
        let range = option.from.min(self.content.len())..option.to.min(self.content.len());
        if !self.content.is_char_boundary(range.start) || !self.content.is_char_boundary(range.end)
        {
            return false;
        }
        self.record_undo();
        self.content = format!(
            "{}{}{}",
            &self.content[..range.start],
            option.insert,
            &self.content[range.end..]
        )
        .into();
        let at = range.start + option.cursor.min(option.insert.len());
        self.selection = at..at;
        self.reversed = false;
        self.field_completion.options.clear();
        cx.emit(Changed);
        cx.notify();
        true
    }

    pub(super) fn dismiss_field_completion(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.field_completions_open() {
            return false;
        }
        self.field_completion.options.clear();
        cx.notify();
        true
    }

    /// The open completions under a plain field, in the menu surface.
    fn field_completion_popup(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.field_completions_open() {
            return None;
        }
        let bounds = self.bounds?;
        // The menu opens under the word being completed, its labels lined
        // up with the word: rows are inset by the menu's 4 px padding and
        // their own 8 px.
        let from = self
            .field_completion
            .options
            .first()
            .map_or(self.cursor(), |option| option.from)
            .min(self.content.len());
        let at = self.position(from) - point(self.scroll_x, self.scroll_y);
        let x = bounds.left() + at.x - px(12.);
        let y = if self.single_line {
            bounds.bottom()
        } else {
            bounds.top() + at.y + self.line_height()
        } + px(8.);
        let active = self.field_completion.index;
        let first = active.saturating_sub(9);
        let rows = self
            .field_completion
            .options
            .iter()
            .enumerate()
            .skip(first)
            .take(10)
            .map(|(index, option)| {
                let selected = index == active;
                div()
                    .id(("field-completion", index))
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .cursor_pointer()
                    .when(selected, |d| d.bg(crate::theme::content(0.1)))
                    .hover(|s| s.bg(crate::theme::content(0.06)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.field_completion.index = index;
                            this.accept_field_completion(cx);
                        }),
                    )
                    .child(
                        div()
                            .font_family(crate::fonts::mono())
                            .text_size(px(12.))
                            .text_color(crate::theme::content(if selected { 1. } else { 0.8 }))
                            .child(option.label.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(crate::theme::content(0.4))
                            .child(option.detail.clone()),
                    )
            })
            .collect::<Vec<_>>();
        Some(
            gpui::deferred(
                gpui::anchored().position(point(x, y)).child(
                    div()
                        .occlude()
                        .min_w(px(240.))
                        .max_w(px(420.))
                        .p(px(4.))
                        .rounded_lg()
                        .border_1()
                        .border_color(crate::theme::content(0.1))
                        .bg(crate::theme::floating_fill())
                        .shadow(crate::popover::shadow())
                        .flex()
                        .flex_col()
                        .children(rows),
                ),
            )
            .with_priority(50)
            .into_any_element(),
        )
    }

    /// Gives a plain field undo and redo, as the code editor has.
    pub(crate) fn set_undoable(&mut self) {
        self.field_history.get_or_insert_with(FieldHistory::default);
    }
    pub(crate) fn set_highlighter(&mut self, highlighter: Highlighter) {
        self.highlighter = Some(highlighter);
    }
    pub(crate) fn set_alternate_submit(&mut self, value: bool) {
        self.alternate_submit = value;
    }
    /// A field that is a small text box: it wraps and grows to `max_lines`,
    /// Enter starts a new line, and Cmd/Ctrl+Enter submits.
    pub(crate) fn set_multiline(&mut self, max_lines: f32) {
        self.single_line = false;
        self.secondary_submit = true;
        self.height = self.line_height;
        self.min_height = self.line_height;
        self.max_height = self.line_height * max_lines;
    }
    /// A password field: drawn as asterisks, never copied or cut, and
    /// read to the platform (input methods, accessibility) masked.
    pub(crate) fn set_secret(&mut self, secret: bool) {
        self.secret = secret;
        self.revealed = false;
    }
    /// Whether the text is drawn and read to the platform as asterisks: a
    /// password field, unless its eye button shows it. Copy and cut stay off
    /// either way.
    fn masked(&self) -> bool {
        self.secret && !self.revealed
    }
    /// A password field's eye button: shows or hides the text, without
    /// moving the caret or taking the focus from the field.
    fn reveal_button(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let revealed = self.revealed;
        div()
            .id("mongster-input-reveal")
            .role(Role::Button)
            .aria_label(if revealed {
                "Hide password"
            } else {
                "Show password"
            })
            .flex_shrink_0()
            .size(px(22.))
            .rounded_md()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(crate::theme::content(0.08)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.revealed = !this.revealed;
                    cx.notify();
                }),
            )
            .child(
                crate::theme::icon(if revealed { "eye-off" } else { "eye" }, 14.)
                    .text_color(crate::theme::content(0.55)),
            )
            .into_any_element()
    }
    pub(crate) fn set_read_only(&mut self, value: bool) {
        self.read_only = value;
    }
    pub(crate) fn set_font_size(&mut self, size: f32) {
        self.font_size = size;
    }
    pub(crate) fn set_centered(&mut self, centered: bool) {
        self.centered = centered;
    }
    pub(crate) fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.manual_scroll = false;
        self.reveal_pending = self.reveal_in_parent;
        let range = self.clip_range(range);
        self.unfold_range(&range);
        self.reveal_code();
        self.selection = range;
        self.reversed = false;
        cx.notify();
    }
    /// An empty field passes document and line navigation to its parent.
    fn yields_navigation(&self, cx: &mut Context<Self>) -> bool {
        let yields = self.code.is_none()
            && !self.single_line
            && self.content.is_empty()
            && !self.is_composing();
        if yields {
            cx.propagate();
        }
        yields
    }
    pub(crate) fn set_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.manual_scroll = false;
        self.reveal_pending = self.reveal_in_parent;
        self.clear_folds();
        self.content = text.into();
        self.lines.clear();
        self.code_changed();
        self.selection = self.content.len()..self.content.len();
        self.reversed = false;
        self.marked = None;
        self.scroll_x = px(0.);
        self.scroll_y = px(0.);
        // Text set by the app (a `{}` on focus, a picked query) is not typed:
        // completions wait for a key.
        self.field_completion.options.clear();
        self.field_completion.key = Some((self.content.clone(), self.content.len()));
        cx.emit(Changed);
        cx.notify();
    }
    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }
    /// Layouts and native text callbacks can still refer to the previous value.
    /// Every cursor and edit range must index the current UTF-8 buffer.
    fn clip_offset(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.content.len());
        while !self.content.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }
    fn clip_range(&self, range: Range<usize>) -> Range<usize> {
        let start = self.clip_offset(range.start);
        let end = self.clip_offset(range.end);
        start.min(end)..start.max(end)
    }
    fn replacement_range(&self, range: Option<Range<usize>>) -> Range<usize> {
        self.clip_range(
            range
                .map(|range| self.range8(range))
                .or_else(|| self.marked.clone())
                .unwrap_or_else(|| self.selection.clone()),
        )
    }
    fn cursor(&self) -> usize {
        self.clip_offset(if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        })
    }
    fn scroll(
        &mut self,
        event: &gpui::ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.code.is_some() {
            self.code_scroll(event, window, cx);
            return;
        }
        if self.single_line {
            return;
        }
        let line_height = px(self.line_height);
        let total = self
            .lines
            .iter()
            .map(|line| line.size(line_height).height)
            .fold(px(0.), |a, b| a + b);
        let viewport = self.bounds.map_or(px(0.), |b| b.size.height);
        let max_scroll = (total - viewport).max(px(0.));
        if max_scroll <= px(0.) {
            return;
        }
        let next =
            (self.scroll_y - event.delta.pixel_delta(line_height).y).clamp(px(0.), max_scroll);
        if next == self.scroll_y {
            // Let the surrounding page scroll once the textarea reaches an edge.
            return;
        }
        self.scroll_y = next;
        self.manual_scroll = true;
        cx.stop_propagation();
        cx.notify();
    }
    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.manual_scroll = false;
        self.reveal_pending = self.reveal_in_parent;
        self.reveal_code();
        self.clear_completion();
        let offset = self.clip_offset(offset);
        self.selection = offset..offset;
        self.reversed = false;
        cx.notify();
    }
    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.manual_scroll = false;
        self.reveal_pending = self.reveal_in_parent;
        self.reveal_code();
        let offset = self.clip_offset(offset);
        self.selection = self.clip_range(self.selection.clone());
        if self.reversed {
            self.selection.start = offset;
        } else {
            self.selection.end = offset;
        }
        if self.selection.start > self.selection.end {
            self.reversed = !self.reversed;
            self.selection = self.selection.end..self.selection.start;
        }
        cx.notify();
    }
    fn prev(&self, at: usize) -> usize {
        if let Some(at) = self.folded_boundary(at, true) {
            return at;
        }
        if self.code.is_some() {
            return self.content[..at]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(at, _)| at);
        }
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(ix, _)| (ix < at).then_some(ix))
            .unwrap_or(0)
    }
    fn next(&self, at: usize) -> usize {
        if let Some(at) = self.folded_boundary(at, false) {
            return at;
        }
        if self.code.is_some() {
            return self.content[at..]
                .grapheme_indices(true)
                .nth(1)
                .map_or(self.content.len(), |(next, _)| at + next);
        }
        self.content
            .grapheme_indices(true)
            .find_map(|(ix, _)| (ix > at).then_some(ix))
            .unwrap_or(self.content.len())
    }
    fn from16(&self, offset: usize) -> usize {
        from16(&self.content, offset)
    }
    fn to16(&self, offset: usize) -> usize {
        self.content[..self.clip_offset(offset)]
            .encode_utf16()
            .count()
    }
    fn range16(&self, r: Range<usize>) -> Range<usize> {
        let r = self.clip_range(r);
        self.to16(r.start)..self.to16(r.end)
    }
    fn range8(&self, r: Range<usize>) -> Range<usize> {
        self.clip_range(self.from16(r.start)..self.from16(r.end))
    }
    fn line_height(&self) -> Pixels {
        px(if self.single_line {
            self.height
        } else {
            self.line_height
        })
    }
    fn previous_word(&self) -> usize {
        self.content
            .unicode_word_indices()
            .rev()
            .find_map(|(start, _)| (start < self.cursor()).then_some(start))
            .unwrap_or(0)
    }
    fn next_word(&self) -> usize {
        self.content
            .unicode_word_indices()
            .map(|(start, word)| start + word.len())
            .find(|end| *end > self.cursor())
            .unwrap_or(self.content.len())
    }
    fn line_edge(&self, end: bool) -> usize {
        if self.code.is_some() {
            if self.word_wrap() {
                let p = self.code_position(self.cursor());
                return self.code_index(point(if end { px(f32::MAX) } else { px(0.) }, p.y));
            }
            let at = self.cursor();
            return if end {
                self.content[at..]
                    .find('\n')
                    .map_or(self.content.len(), |n| at + n)
            } else {
                self.content[..at].rfind('\n').map_or(0, |n| n + 1)
            };
        }
        if self.single_line {
            return if end { self.content.len() } else { 0 };
        }
        let p = self.position(self.cursor());
        self.index(point(if end { px(f32::MAX) } else { px(0.) }, p.y))
    }
    fn vertical(&self, down: bool) -> usize {
        if self.code.is_some() {
            return self.code_vertical(down);
        }
        let p = self.position(self.cursor());
        let y = p.y + self.line_height() * if down { 1. } else { -1. };
        if y < px(0.) {
            0
        } else {
            self.index(point(p.x, y))
        }
    }
    fn normalized<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if self.single_line && text.contains(['\r', '\n']) {
            Cow::Owned(text.replace("\r\n", " ").replace(['\r', '\n'], " "))
        } else {
            Cow::Borrowed(text)
        }
    }
    fn position(&self, at: usize) -> Point<Pixels> {
        if self.code.is_some() {
            return self.code_position(at);
        }
        let mut base = 0;
        let mut y = px(0.);
        for line in &self.lines {
            if at <= base + line.len() {
                return line
                    .position_for_index(at - base, self.line_height())
                    .unwrap_or_default()
                    + point(px(0.), y);
            }
            base += line.len() + 1;
            y += line.size(self.line_height()).height;
        }
        point(px(0.), y)
    }
    fn index(&self, p: Point<Pixels>) -> usize {
        // The placeholder is painted as text, but is never editable content.
        if self.content.is_empty() {
            return 0;
        }
        if self.code.is_some() {
            return self.clip_offset(self.code_index(p));
        }
        let mut base = 0;
        let mut y = p.y;
        for line in &self.lines {
            let h = line.size(self.line_height()).height;
            if y < h {
                let at = base
                    + line
                        .closest_index_for_position(point(p.x, y.max(px(0.))), self.line_height())
                        .unwrap_or_else(|ix| ix);
                return self.clip_offset(at);
            }
            y -= h;
            base += line.len() + 1;
        }
        self.content.len()
    }
    fn mouse_index(&self, p: Point<Pixels>) -> usize {
        self.bounds
            .map(|b| self.index(p - b.origin + point(self.scroll_x, self.scroll_y)))
            .unwrap_or(0)
            .min(self.content.len())
    }
    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(
            if self.selection.is_empty() {
                self.prev(self.cursor())
            } else {
                self.selection.start
            },
            cx,
        );
    }
    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(
            if self.selection.is_empty() {
                self.next(self.cursor())
            } else {
                self.selection.end
            },
            cx,
        );
    }
    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.prev(self.cursor()), cx);
    }
    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next(self.cursor()), cx);
    }
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx);
    }
    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_edge(false), cx);
    }
    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_edge(true), cx);
    }
    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        if self.yields_navigation(cx) {
            return;
        }
        self.select_to(self.line_edge(false), cx);
    }
    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        if self.yields_navigation(cx) {
            return;
        }
        self.select_to(self.line_edge(true), cx);
    }
    fn document_start(&mut self, _: &DocumentStart, _: &mut Window, cx: &mut Context<Self>) {
        if self.yields_navigation(cx) {
            return;
        }
        self.move_to(0, cx);
    }
    fn document_end(&mut self, _: &DocumentEnd, _: &mut Window, cx: &mut Context<Self>) {
        if self.yields_navigation(cx) {
            return;
        }
        self.move_to(self.content.len(), cx);
    }
    fn select_document_start(
        &mut self,
        _: &SelectDocumentStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.yields_navigation(cx) {
            return;
        }
        self.select_to(0, cx);
    }
    fn select_document_end(
        &mut self,
        _: &SelectDocumentEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.yields_navigation(cx) {
            return;
        }
        self.select_to(self.content.len(), cx);
    }
    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.previous_word(), cx);
    }
    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.next_word(), cx);
    }
    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        if self.yields_navigation(cx) {
            return;
        }
        self.select_to(self.previous_word(), cx);
    }
    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        if self.yields_navigation(cx) {
            return;
        }
        self.select_to(self.next_word(), cx);
    }
    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if !self.completion_step(true, cx) {
            self.move_to(self.vertical(false), cx);
        }
    }
    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if !self.completion_step(false, cx) {
            self.move_to(self.vertical(true), cx);
        }
    }
    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical(false), cx);
    }
    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical(true), cx);
    }
    fn delete_word_left(&mut self, _: &DeleteWordLeft, w: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            self.select_to(self.previous_word(), cx);
        }
        self.replace_text_in_range(None, "", w, cx);
    }
    fn delete_word_right(&mut self, _: &DeleteWordRight, w: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            self.select_to(self.next_word(), cx);
        }
        self.replace_text_in_range(None, "", w, cx);
    }
    fn delete_to_home(&mut self, _: &DeleteToHome, w: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            self.select_to(self.line_edge(false), cx);
        }
        self.replace_text_in_range(None, "", w, cx);
    }
    fn delete_to_end(&mut self, _: &DeleteToEnd, w: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            self.select_to(self.line_edge(true), cx);
        }
        self.replace_text_in_range(None, "", w, cx);
    }
    fn backspace(&mut self, _: &Backspace, w: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            self.select_to(self.prev(self.cursor()), cx);
        }
        self.replace_text_in_range(None, "", w, cx);
    }
    fn delete(&mut self, _: &Delete, w: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            self.select_to(self.next(self.cursor()), cx);
        }
        self.replace_text_in_range(None, "", w, cx);
    }
    fn newline(&mut self, _: &Newline, w: &mut Window, cx: &mut Context<Self>) {
        if !self.single_line {
            self.replace_text_in_range(None, "\n", w, cx);
        }
    }
    fn submit(&mut self, _: &Submit, w: &mut Window, cx: &mut Context<Self>) {
        // A plain field's completions take Tab; Enter submits past them.
        if self.code.is_none() {
            self.dismiss_field_completion(cx);
        } else if self.accept_completion(cx) {
            return;
        }
        if self.secondary_submit {
            if self.code.is_some() {
                let at = self.selection.start;
                let start = self.content[..at].rfind('\n').map_or(0, |n| n + 1);
                let indent: String = self.content[start..at]
                    .chars()
                    .take_while(|c| matches!(c, ' ' | '\t'))
                    .collect();
                self.replace_text_in_range(None, &format!("\n{indent}"), w, cx);
            } else {
                self.replace_text_in_range(None, "\n", w, cx);
            }
        } else if self.marked.is_none() {
            cx.emit(Submitted);
        }
    }
    fn accept_field_completion_key(
        &mut self,
        _: &AcceptFieldCompletion,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.code.is_some() || !self.accept_field_completion(cx) {
            cx.propagate();
        }
    }
    fn submit_secondary(&mut self, _: &SubmitSecondary, _: &mut Window, cx: &mut Context<Self>) {
        if self.secondary_submit {
            if self.marked.is_none() {
                cx.emit(Submitted);
            }
        } else if self.alternate_submit {
            if self.marked.is_none() {
                cx.emit(AlternateSubmitted);
            }
        } else {
            cx.propagate();
        }
    }
    fn paste(&mut self, _: &Paste, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
            self.replace_text_in_range(None, &text.replace("\r\n", "\n"), w, cx);
        }
    }
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.secret && !self.selection.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selection.clone()].into(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, w: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, w, cx);
        self.replace_text_in_range(None, "", w, cx);
    }
    fn mouse_down(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if cfg!(target_os = "macos") && e.modifiers.control {
            self.open_context_menu(e, w, cx);
            return;
        }
        if self.code_fold_down(e, cx) || self.code_scrollbar_down(e, w, cx) {
            return;
        }
        w.focus(&self.focus, cx);
        self.selecting = true;
        self.drag_position = Some(e.position);
        let ix = self.mouse_index(e.position);
        if e.modifiers.shift {
            self.select_to(ix, cx)
        } else if e.click_count >= 3 {
            let start = self.content[..ix].rfind('\n').map_or(0, |i| i + 1);
            let end = self.content[ix..]
                .find('\n')
                .map_or(self.content.len(), |i| ix + i);
            self.move_to(start, cx);
            self.select_to(end, cx);
        } else if e.click_count == 2 {
            let range = self
                .content
                .split_word_bound_indices()
                .find(|(start, word)| ix >= *start && ix < start + word.len())
                .map(|(start, word)| start..start + word.len())
                .unwrap_or(ix..ix);
            self.move_to(range.start, cx);
            self.select_to(range.end, cx);
        } else {
            self.move_to(ix, cx)
        }
    }
    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.end_drag();
        self.code_scrollbar_up();
    }
    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.code_hover(e, cx);
        self.code_scrollbar_move(e, cx);
    }
    fn end_drag(&mut self) {
        self.selecting = false;
        self.drag_position = None;
        self.autoscroll = None;
    }
    /// Extends a drag selection wherever the pointer goes, not only while it
    /// hovers the field, and keeps scrolling while it is held past an edge.
    fn drag_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        if e.pressed_button != Some(MouseButton::Left) {
            self.end_drag();
            return;
        }
        self.drag_position = Some(e.position);
        self.drag_select(cx);
        if self.autoscroll.is_none() && self.drag_overshoot() != px(0.) {
            self.autoscroll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(16))
                        .await;
                    if !this
                        .update(cx, |input, cx| input.autoscroll_step(cx))
                        .unwrap_or(false)
                    {
                        break;
                    }
                }
            }));
        }
    }
    /// Selects up to the pointer, pinned inside the viewport so the selection
    /// follows the scroll instead of jumping ahead of it.
    fn drag_select(&mut self, cx: &mut Context<Self>) {
        let (Some(p), Some(b)) = (self.drag_position, self.bounds) else {
            return;
        };
        let y = p.y.max(b.top()).min(b.bottom() - px(1.));
        self.select_to(self.mouse_index(point(p.x, y)), cx);
    }
    /// How far the dragging pointer is above (negative) or below the field.
    fn drag_overshoot(&self) -> Pixels {
        match (self.drag_position, self.bounds) {
            _ if self.single_line => px(0.),
            (Some(p), Some(b)) if p.y < b.top() => p.y - b.top(),
            (Some(p), Some(b)) if p.y > b.bottom() => p.y - b.bottom(),
            _ => px(0.),
        }
    }
    fn max_scroll_y(&self) -> Pixels {
        if self.code.is_some() {
            return self.code_max_scroll_y();
        }
        let total = self
            .lines
            .iter()
            .map(|line| line.size(self.line_height()).height)
            .fold(px(0.), |a, b| a + b);
        (total - self.bounds.map_or(px(0.), |b| b.size.height)).max(px(0.))
    }
    fn autoscroll_step(&mut self, cx: &mut Context<Self>) -> bool {
        let overshoot = self.drag_overshoot().as_f32();
        let max = self.max_scroll_y();
        if !self.selecting || overshoot == 0. || max <= px(0.) {
            self.autoscroll = None;
            return false;
        }
        // Speed grows with distance past the edge, like native text views.
        let limit = self.line_height * 3.;
        let step = (overshoot / 4.).clamp(-limit, limit);
        let step = if step.abs() < 1. { step.signum() } else { step };
        self.scroll_y = (self.scroll_y + px(step)).max(px(0.)).min(max);
        self.drag_select(cx);
        true
    }
}
/// GPUI only delivers `on_mouse_move` while the field is hovered, so a drag
/// selection listens at the window level until the button is released.
fn paint_drag_listener(input: &Entity<Input>, w: &mut Window, cx: &App) {
    if !input.read(cx).selecting {
        return;
    }
    let input = input.clone();
    w.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
        if phase == gpui::DispatchPhase::Capture {
            input.update(cx, |input, cx| input.drag_move(e, cx));
        }
    });
}
fn from16(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units + ch.len_utf16() > offset {
            return byte;
        }
        units += ch.len_utf16();
    }
    text.len()
}

impl Input {
    /// Applies an edit from native or programmatic text input.
    fn replace_range(&mut self, r: Option<Range<usize>>, text: &str, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        self.manual_scroll = false;
        self.reveal_pending = self.reveal_in_parent;
        let r = self.replacement_range(r);
        let normalized = self.normalized(text);
        if self.code.is_some() && !self.accept_code_edit(&r, &normalized, cx) {
            return;
        }
        let mut normalized = normalized.into_owned();
        if let Some(limit) = self.max_chars {
            let remaining = limit.saturating_sub(
                self.content[..r.start].encode_utf16().count()
                    + self.content[r.end..].encode_utf16().count(),
            );
            normalized = limit_utf16(&normalized, remaining);
        }
        self.record_undo();
        let text = bounded(
            &normalized,
            (if self.code.is_some() {
                code::MAX_TEXT_BYTES
            } else {
                MAX_BYTES
            })
            .saturating_sub(self.content.len() - (r.end - r.start)),
        );
        self.map_code_folds(&r, text.len());
        self.content = format!(
            "{}{}{}",
            &self.content[..r.start],
            text,
            &self.content[r.end..]
        )
        .into();
        let end = r.start + text.len();
        self.code_changed();
        self.selection = end..end;
        self.reversed = false;
        self.marked = None;
        cx.emit(Changed);
        cx.notify();
    }
}
impl EntityInputHandler for Input {
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        !self.read_only
    }
    fn text_input_configuration(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::TextInputConfiguration {
        let _ = cx;
        let enabled = false;
        gpui::TextInputConfiguration {
            autocorrect: enabled,
            suggestions: enabled,
            ..Default::default()
        }
    }

    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.range8(r);
        *actual = Some(self.range16(r.clone()));
        Some(if self.masked() {
            "*".repeat(self.content[r].encode_utf16().count())
        } else {
            self.content[r].into()
        })
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range16(self.selection.clone()),
            reversed: self.reversed,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|r| self.range16(r))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.emit(Changed);
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_range(r, text, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        self.manual_scroll = false;
        self.reveal_pending = self.reveal_in_parent;
        let r = self.replacement_range(r);
        let normalized = self.normalized(text);
        if self.code.is_some() && !self.accept_code_edit(&r, &normalized, cx) {
            return;
        }
        let mut normalized = normalized.into_owned();
        if let Some(limit) = self.max_chars {
            let remaining = limit.saturating_sub(
                self.content[..r.start].encode_utf16().count()
                    + self.content[r.end..].encode_utf16().count(),
            );
            normalized = limit_utf16(&normalized, remaining);
        }
        self.record_undo();
        let text = bounded(
            &normalized,
            (if self.code.is_some() {
                code::MAX_TEXT_BYTES
            } else {
                MAX_BYTES
            })
            .saturating_sub(self.content.len() - (r.end - r.start)),
        );
        self.map_code_folds(&r, text.len());
        self.content = format!(
            "{}{}{}",
            &self.content[..r.start],
            text,
            &self.content[r.end..]
        )
        .into();
        let text = text.to_owned();
        self.code_changed();
        self.marked = (!text.is_empty()).then_some(r.start..r.start + text.len());
        let selection = selection
            .map(|s| r.start + from16(&text, s.start)..r.start + from16(&text, s.end))
            .unwrap_or(r.start + text.len()..r.start + text.len());
        self.selection = self.clip_range(selection);
        self.reversed = false;
        cx.emit(Changed);
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let r = self.range8(r);
        let origin =
            self.bounds?.origin + self.position(r.start) - point(self.scroll_x, self.scroll_y);
        Some(Bounds::new(origin, size(px(2.), self.line_height())))
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.to16(self.mouse_index(p)))
    }
}
fn limit_utf16(text: &str, units: usize) -> String {
    let mut used = 0;
    text.chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= units
        })
        .collect()
}
fn bounded(text: &str, max: usize) -> &str {
    let mut n = max.min(text.len());
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    &text[..n]
}

struct InputElement {
    input: Entity<Input>,
}
struct PaintState {
    lines: Vec<WrappedLine>,
    scroll: Point<Pixels>,
}
impl IntoElement for InputElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for InputElement {
    type RequestLayoutState = ();
    type PrepaintState = PaintState;
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let i = self.input.read(cx);
        if i.single_line || i.content.is_empty() {
            style.size.height = px(i.height).into();
            return (w.request_layout(style, [], cx), ());
        }
        // Grow with the wrapped draft, like the auto-resizing textarea.
        let text = i.display_text();
        let font_size = px(i.font_size);
        let (line_height, min_height, max_height) = (i.line_height, i.min_height, i.max_height);
        let font = w.text_style().font();
        let layout = w.request_measured_layout(style, move |known, available, w, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color: Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let height = w
                .text_system()
                .shape_text(text.clone(), font_size, &[run], width, None)
                .map(|lines| {
                    lines
                        .iter()
                        .map(|line| line.size(px(line_height)).height)
                        .fold(px(0.), |a, b| a + b)
                })
                .unwrap_or_default();
            size(
                width.unwrap_or_default(),
                height.max(px(min_height)).min(px(max_height)),
            )
        });
        (layout, ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) -> PaintState {
        let i = self.input.read(cx);
        let style = w.text_style();
        let placeholder = i.content.is_empty();
        let text = i.display_text();
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color: match (placeholder, i.placeholder_alpha) {
                // Re-ink every paint so a theme switch never strands the
                // placeholder in the previous theme's color.
                (true, Some(alpha)) => crate::theme::content(alpha),
                (true, None) if !i.single_line => crate::theme::content(0.4),
                _ => style.color,
            },
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let marked = i.marked.as_ref();
        let syntax: Vec<(Range<usize>, Hsla)> = match (placeholder, i.highlighter) {
            (false, Some(highlight)) => highlight(&i.content)
                .into_iter()
                .filter(|(range, _)| {
                    range.end <= i.content.len()
                        && i.content.is_char_boundary(range.start)
                        && i.content.is_char_boundary(range.end)
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut boundaries = vec![0, text.len()];
        for range in marked
            .into_iter()
            .chain(syntax.iter().map(|(range, _)| range))
        {
            boundaries.extend([range.start, range.end]);
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        let runs: Vec<_> = boundaries
            .windows(2)
            .filter(|pair| pair[0] < pair[1])
            .map(|pair| {
                let at = pair[0];
                let color = if let Some((_, color)) =
                    syntax.iter().find(|(range, _)| range.contains(&at))
                {
                    *color
                } else {
                    run.color
                };
                TextRun {
                    len: pair[1] - at,
                    color,
                    underline: marked
                        .filter(|range| range.contains(&at))
                        .map(|_| UnderlineStyle {
                            color: Some(style.color),
                            thickness: px(1.),
                            wavy: false,
                        }),
                    ..run.clone()
                }
            })
            .collect();
        let lines: Vec<_> = w
            .text_system()
            .shape_text(
                text,
                px(i.font_size),
                &runs,
                (!i.single_line).then_some(bounds.size.width),
                None,
            )
            .unwrap_or_default()
            .into_iter()
            .collect();
        // Compute caret position against the new layout before choosing scroll.
        let cursor = i.cursor();
        let mut base = 0;
        let mut y = px(0.);
        let line_height = i.line_height();
        let mut caret = point(px(0.), px(0.));
        for line in &lines {
            if cursor <= base + line.len() {
                caret = line
                    .position_for_index(cursor - base, line_height)
                    .unwrap_or_default()
                    + point(px(0.), y);
                break;
            }
            base += line.len() + 1;
            y += line.size(line_height).height;
        }
        // Single-line fields never wrap or scroll vertically. In particular,
        // a line taller than its viewport used to alternate between 0 and 2 px
        // on every repaint, making even the empty placeholder visibly jump.
        let scroll_y = if i.manual_scroll {
            i.scroll_y
        } else if i.single_line || caret.y < i.scroll_y {
            caret.y
        } else if caret.y + line_height > i.scroll_y + bounds.size.height {
            caret.y + line_height - bounds.size.height
        } else {
            i.scroll_y
        };
        let scroll_x = if !i.single_line || placeholder {
            px(0.)
        } else if caret.x < i.scroll_x {
            caret.x
        } else if caret.x + px(2.) > i.scroll_x + bounds.size.width {
            (caret.x + px(2.) - bounds.size.width).max(px(0.))
        } else {
            i.scroll_x
        };
        let pending = i.reveal_pending;
        let reveal = pending && i.focus.is_focused(w);
        if reveal {
            w.request_autoscroll(Bounds::new(
                bounds.origin + caret - point(scroll_x, scroll_y + px(8.)),
                size(px(2.), line_height + px(16.)),
            ));
        }
        // Consume the request once. Repainting or manually scrolling a focused
        // document must not keep snapping back to its last caret position.
        if pending {
            self.input
                .update(cx, |input, _| input.reveal_pending = false);
        }
        PaintState {
            lines,
            scroll: point(scroll_x, scroll_y),
        }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        state: &mut PaintState,
        w: &mut Window,
        cx: &mut App,
    ) {
        paint_drag_listener(&self.input, w, cx);
        let i = self.input.read(cx);
        let focus = i.focus.clone();
        let selection = i.selection.clone();
        let cursor = i.cursor();
        let line_height = i.line_height();
        let center_offset = if i.centered && i.single_line {
            (bounds.size.width
                - state
                    .lines
                    .first()
                    .map(|line| line.size(line_height).width)
                    .unwrap_or_default())
            .max(px(0.))
                / 2.
        } else {
            px(0.)
        };
        w.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        w.with_content_mask(Some(ContentMask { bounds }), |w| {
            let mut base = 0;
            let x = bounds.left() - state.scroll.x + center_offset;
            let mut y = bounds.top() - state.scroll.y;
            for line in &state.lines {
                let height = line.size(line_height).height;
                if y + height >= bounds.top() && y < bounds.bottom() {
                    let start = selection.start.saturating_sub(base).min(line.len());
                    let end = selection.end.saturating_sub(base).min(line.len());
                    if start < end {
                        let a = line
                            .position_for_index(start, line_height)
                            .unwrap_or_default();
                        let b = line
                            .position_for_index(end, line_height)
                            .unwrap_or_default();
                        let mut sy = a.y;
                        while sy <= b.y {
                            let left = if sy == a.y { a.x } else { px(0.) };
                            let right = if sy == b.y { b.x } else { bounds.size.width };
                            w.paint_quad(fill(
                                Bounds::new(
                                    point(x + left, y + sy),
                                    size((right - left).max(px(1.)), line_height),
                                ),
                                crate::theme::text_selection(),
                            ));
                            sy += line_height;
                        }
                    }
                    let _ = line.paint(point(x, y), line_height, TextAlign::Left, None, w, cx);
                    if focus.is_focused(w)
                        && selection.is_empty()
                        && cursor >= base
                        && cursor <= base + line.len()
                    {
                        let p = line
                            .position_for_index(cursor - base, line_height)
                            .unwrap_or_default();
                        w.paint_quad(fill(
                            Bounds::new(point(x + p.x, y + p.y), size(px(1.5), line_height)),
                            crate::theme::content(1.),
                        ));
                    }
                }
                base += line.len() + 1;
                y += height;
            }
        });
        self.input.update(cx, |i, _| {
            i.lines = std::mem::take(&mut state.lines);
            i.bounds = Some(Bounds::new(
                bounds.origin + point(center_offset, px(0.)),
                bounds.size,
            ));
            i.scroll_x = state.scroll.x;
            i.scroll_y = state.scroll.y;
        });
    }
}
impl Render for Input {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_field_completions(window);
        div()
            .id("mongster-text-input")
            .relative()
            .role(if self.single_line {
                Role::TextInput
            } else {
                Role::MultilineTextInput
            })
            .aria_label(self.label.clone())
            .aria_value(if self.masked() {
                "*".repeat(self.content.chars().count()).into()
            } else {
                self.content.clone()
            })
            .tab_index(0)
            .w_full()
            .min_w_0()
            .key_context(if self.code.is_some() {
                "MongsterInput CodeEditor"
            } else {
                "MongsterInput"
            })
            .when(self.code.is_some(), |d| {
                d.h_full().font_family(crate::fonts::mono())
            })
            .track_focus(&self.focus)
            .cursor(if self.code_rail_hovered() {
                CursorStyle::Arrow
            } else {
                CursorStyle::IBeam
            })
            .on_action(cx.listener(Self::start_completion))
            .on_action(cx.listener(Self::dismiss_completion))
            .on_action(cx.listener(Self::fold))
            .on_action(cx.listener(Self::unfold))
            .on_action(cx.listener(Self::fold_all))
            .on_action(cx.listener(Self::unfold_all))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::outdent))
            .on_scroll_wheel(cx.listener(Self::scroll))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::document_start))
            .on_action(cx.listener(Self::document_end))
            .on_action(cx.listener(Self::select_document_start))
            .on_action(cx.listener(Self::select_document_end))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::delete_to_home))
            .on_action(cx.listener(Self::delete_to_end))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::submit_secondary))
            .on_action(cx.listener(Self::accept_field_completion_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::open_context_menu))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .child(if self.code.is_some() {
                code::CodeElement { input: cx.entity() }.into_any_element()
            } else if self.secret {
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(InputElement { input: cx.entity() }),
                    )
                    .child(self.reveal_button(cx))
                    .into_any_element()
            } else {
                InputElement { input: cx.entity() }.into_any_element()
            })
            .children(self.code_tooltip())
            .children(self.completion_popup(cx))
            .children(self.field_completion_popup(cx))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                // Escape closes a plain field's completions before anything
                // else hears it.
                if event.keystroke.key == "escape" && this.dismiss_field_completion(cx) {
                    cx.stop_propagation();
                }
            }))
            .children(self.editing_menu(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn utf16_and_bounded_paste_respect_unicode() {
        assert_eq!(from16("a🙂漢", 1), 1);
        assert_eq!(from16("a🙂漢", 2), 1);
        assert_eq!(from16("a🙂漢", 3), 5);
        assert_eq!(bounded("🙂a", 3), "");
    }
}

#[cfg(test)]
mod native_input_tests {
    use super::*;
    use gpui::{TestAppContext, WindowBounds, WindowHandle, WindowOptions};

    fn field(cx: &mut TestAppContext, single_line: bool) -> WindowHandle<Input> {
        let window = cx.update(|cx| {
            bind(cx);
            crate::popover::bind(cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(260.), px(100.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(if single_line {
                        Input::search
                    } else {
                        Input::new
                    })
                },
            )
            .unwrap()
        });
        window
            .update(cx, |input, w, cx| w.focus(&input.focus, cx))
            .unwrap();
        cx.refresh().unwrap();
        window
    }
    #[gpui::test]
    fn context_menu_preserves_selection_copies_pastes_and_restores_focus(cx: &mut TestAppContext) {
        let window = field(cx, false);
        replace(window, "hello world", cx);
        window
            .update(cx, |input, _, cx| input.select_range(0..5, cx))
            .unwrap();
        cx.refresh().unwrap();
        let position = window
            .update(cx, |input, _, _| input.position(2) + point(px(0.), px(8.)))
            .unwrap();
        cx.update_window(window.into(), |_, w, cx| {
            w.dispatch_event(
                gpui::PlatformInput::MouseDown(MouseDownEvent {
                    position,
                    button: MouseButton::Right,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
        })
        .unwrap();
        cx.refresh().unwrap();
        window
            .update(cx, |input, _, _| {
                assert!(input.context_menu.is_some());
                assert_eq!(input.selection, 0..5);
                assert!(!input.selecting);
            })
            .unwrap();
        // Cut is first, Copy second. Exercise the real menu's keyboard path.
        cx.simulate_keystrokes(window.into(), "down enter");
        cx.run_until_parked();
        window
            .update(cx, |input, w, cx| {
                assert!(input.context_menu.is_none());
                assert!(input.focus.is_focused(w));
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().as_deref(),
                    Some("hello")
                );
                assert_eq!(input.content.as_ref(), "hello world");
                cx.write_to_clipboard(ClipboardItem::new_string("replacement".into()));
                input.open_context_menu(
                    &MouseDownEvent {
                        position,
                        button: MouseButton::Right,
                        ..Default::default()
                    },
                    w,
                    cx,
                );
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.simulate_keystrokes(window.into(), "down down enter");
        cx.run_until_parked();
        window
            .update(cx, |input, w, _| {
                assert_eq!(input.content.as_ref(), "replacement world");
                assert!(input.focus.is_focused(w));
            })
            .unwrap();
    }

    #[gpui::test]
    fn context_menu_moves_caret_outside_selection_and_escape_preserves_text(
        cx: &mut TestAppContext,
    ) {
        let window = field(cx, true);
        replace(window, "hello world", cx);
        window
            .update(cx, |input, w, cx| {
                input.select_range(0..2, cx);
                input.open_context_menu(
                    &MouseDownEvent {
                        position: input.position(8) + point(px(0.), px(8.)),
                        button: MouseButton::Right,
                        ..Default::default()
                    },
                    w,
                    cx,
                );
                assert_eq!(input.selection, 8..8);
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        window
            .update(cx, |input, w, _| {
                assert!(input.context_menu.is_none());
                assert!(input.focus.is_focused(w));
                assert_eq!(input.content.as_ref(), "hello world");
            })
            .unwrap();
    }

    #[gpui::test]
    fn bounded_textarea_wheel_scroll_survives_repaint_and_typing_reveals_caret(
        cx: &mut TestAppContext,
    ) {
        let window = field(cx, false);
        window
            .update(cx, |input, _, cx| {
                input.height = 60.;
                input.min_height = 60.;
                input.max_height = 60.;
                input.set_text("Read each line of these instructions.\n".repeat(30), cx);
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let (before, position) = window
            .update(visual, |input, _, _| {
                (input.scroll_y, input.bounds.unwrap().center())
            })
            .unwrap();
        assert!(before > px(80.));
        visual.simulate_event(gpui::ScrollWheelEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(80.))),
            modifiers: Default::default(),
            touch_phase: gpui::TouchPhase::Moved,
        });
        visual.run_until_parked();
        let scrolled = window
            .update(visual, |input, _, _| {
                assert!(input.manual_scroll);
                input.scroll_y
            })
            .unwrap();
        assert!(scrolled < before);
        window.update(visual, |_, _, cx| cx.notify()).unwrap();
        visual.run_until_parked();
        assert_eq!(
            window.update(visual, |input, _, _| input.scroll_y).unwrap(),
            scrolled
        );
        visual.simulate_input("Additional instruction");
        visual.run_until_parked();
        window
            .update(visual, |input, _, _| {
                assert!(!input.manual_scroll);
                assert!(input.scroll_y > scrolled);
            })
            .unwrap();
    }
    fn replace(window: WindowHandle<Input>, text: &str, cx: &mut TestAppContext) {
        window
            .update(cx, |input, w, cx| {
                input.select_all(&SelectAll, w, cx);
                input.replace_text_in_range(None, text, w, cx);
            })
            .unwrap();
        cx.refresh().unwrap();
    }
    fn selected(input: &Entity<Input>, cx: &TestAppContext) -> String {
        input.read_with(cx, |i, _| i.content[i.selection.clone()].to_string())
    }

    #[gpui::test]
    fn keyboard_selection_dispatches_in_search_and_multiline_input(cx: &mut TestAppContext) {
        let modifier = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        let word_modifier = if cfg!(target_os = "macos") {
            "alt"
        } else {
            "ctrl"
        };
        let start = if cfg!(target_os = "macos") {
            "cmd-left"
        } else {
            "home"
        };
        let end = if cfg!(target_os = "macos") {
            "cmd-right"
        } else {
            "end"
        };
        let select_start = if cfg!(target_os = "macos") {
            "cmd-shift-left"
        } else {
            "shift-home"
        };
        let select_end = if cfg!(target_os = "macos") {
            "cmd-shift-right"
        } else {
            "shift-end"
        };
        for single_line in [true, false] {
            let window = field(cx, single_line);
            let input = window.root(cx).unwrap();
            replace(window, "alpha café omega", cx);
            cx.simulate_keystrokes(window.into(), select_start);
            assert_eq!(selected(&input, cx), "alpha café omega");
            assert!(input.read_with(cx, |i, _| i.reversed));
            cx.simulate_keystrokes(
                window.into(),
                &format!("right {word_modifier}-shift-left {modifier}-c"),
            );
            assert_eq!(selected(&input, cx), "omega");
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some("omega")
            );
            cx.simulate_keystrokes(
                window.into(),
                &format!("{start} shift-right shift-left {select_end}"),
            );
            assert_eq!(selected(&input, cx), "alpha café omega");
            assert!(!input.read_with(cx, |i, _| i.reversed));
            cx.simulate_keystrokes(window.into(), &format!("{end} {word_modifier}-backspace"));
            assert_eq!(
                input.read_with(cx, |i, _| i.content.to_string()),
                "alpha café "
            );
            replace(window, "café e\u{301}🙂", cx);
            cx.simulate_keystrokes(window.into(), "shift-left shift-left");
            assert_eq!(selected(&input, cx), "e\u{301}🙂");
            cx.simulate_input(window.into(), "X");
            assert_eq!(input.read_with(cx, |i, _| i.content.to_string()), "café X");
        }
    }

    #[gpui::test]
    fn multiline_line_and_document_selection_preserve_the_anchor(cx: &mut TestAppContext) {
        let window = field(cx, false);
        let input = window.root(cx).unwrap();
        replace(window, "first line\nsecond word\nlast line", cx);
        let (start, end, select_start, select_end, doc_start, doc_end) =
            if cfg!(target_os = "macos") {
                (
                    "cmd-left",
                    "cmd-right",
                    "cmd-shift-left",
                    "cmd-shift-right",
                    "cmd-up",
                    "cmd-shift-down",
                )
            } else {
                (
                    "home",
                    "end",
                    "shift-home",
                    "shift-end",
                    "ctrl-home",
                    "ctrl-shift-end",
                )
            };
        cx.simulate_keystrokes(window.into(), &format!("{start} up {end} {select_start}"));
        assert_eq!(selected(&input, cx), "second word");
        cx.simulate_keystrokes(window.into(), &format!("left {select_end}"));
        assert_eq!(selected(&input, cx), "second word");
        cx.simulate_keystrokes(window.into(), "left shift-down");
        assert_eq!(selected(&input, cx), "second word\n");
        cx.simulate_keystrokes(window.into(), &format!("{doc_start} {doc_end}"));
        assert_eq!(selected(&input, cx), "first line\nsecond word\nlast line");
        replace(
            window,
            "A long input line that wraps around the field width several times to check visual line selection.",
            cx,
        );
        assert!(input.read_with(cx, |i, _| !i.lines[0].wrap_boundaries().is_empty()));
        cx.simulate_keystrokes(window.into(), select_start);
        let last_visual_line = selected(&input, cx);
        assert!(
            last_visual_line.ends_with("selection.")
                && last_visual_line.len() < input.read_with(cx, |i, _| i.content.len())
        );
    }

    #[gpui::test]
    fn search_repaints_keep_placeholder_still_and_long_queries_scroll_horizontally(
        cx: &mut TestAppContext,
    ) {
        let window = field(cx, true);
        let input = window.root(cx).unwrap();
        let bounds = input.read_with(cx, |i, _| i.bounds.unwrap());
        for _ in 0..12 {
            cx.refresh().unwrap();
            input.read_with(cx, |i, _| {
                assert_eq!(
                    i.scroll_y,
                    px(0.),
                    "placeholder must stay on the same baseline"
                );
                assert_eq!(i.bounds.unwrap(), bounds);
            });
        }
        replace(window, &"a long search query 🙂 ".repeat(20), cx);
        input.read_with(cx, |i, _| {
            assert_eq!(i.scroll_y, px(0.));
            assert!(i.scroll_x > px(0.));
            assert_eq!(i.lines.len(), 1);
            assert!(i.lines[0].wrap_boundaries().is_empty());
            let caret = i.position(i.cursor()).x - i.scroll_x;
            assert!(caret >= px(0.) && caret < bounds.size.width);
            let click = bounds.origin + point(px(30.), px(10.));
            let at = i.mouse_index(click);
            assert!(at > 0 && i.content.is_char_boundary(at));
        });
        cx.simulate_keystrokes(
            window.into(),
            if cfg!(target_os = "macos") {
                "cmd-left"
            } else {
                "home"
            },
        );
        cx.refresh().unwrap();
        assert_eq!(input.read_with(cx, |i, _| i.scroll_x), px(0.));
        replace(window, "first\nsecond\r\nthird", cx);
        assert_eq!(
            input.read_with(cx, |i, _| i.content.to_string()),
            "first second third"
        );
        replace(window, "", cx);
        for _ in 0..6 {
            cx.refresh().unwrap();
            assert_eq!(
                input.read_with(cx, |i, _| (i.scroll_x, i.scroll_y)),
                (px(0.), px(0.))
            );
        }
    }
}
