//! Find, on Ctrl+F (⌘+F on macOS): a small bar over the document dialog's
//! editor and over the results, as the code editor searches.
use crate::input::Input;
use crate::theme::*;
use gpui::{
    AnyElement, App, Context, Entity, KeyBinding, MouseButton, Render, SharedString, actions, div,
    prelude::*, px,
};
use std::ops::Range;

actions!(mongster_find, [Find, FindPrevious, CloseFind]);

/// Where Find opens, and the keys its bar takes.
pub(crate) const DOCUMENT_CONTEXT: &str = "MongsterDocument";
pub(crate) const RESULTS_CONTEXT: &str = "MongsterResults";
pub(crate) const BAR_CONTEXT: &str = "MongsterFind";

pub(crate) fn bind(cx: &mut App) {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    cx.bind_keys([
        KeyBinding::new(&format!("{modifier}-f"), Find, Some(DOCUMENT_CONTEXT)),
        KeyBinding::new(&format!("{modifier}-f"), Find, Some(RESULTS_CONTEXT)),
        // Enter finds the next match through the field's own submit.
        KeyBinding::new("shift-enter", FindPrevious, Some(BAR_CONTEXT)),
        KeyBinding::new("escape", CloseFind, Some(BAR_CONTEXT)),
    ]);
}

/// Every place `query` appears in `text`, ignoring case, as byte ranges.
pub(crate) fn find_all(text: &str, query: &str) -> Vec<Range<usize>> {
    let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if query.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut skip_to = 0;
    for (start, _) in text.char_indices() {
        if start < skip_to {
            continue;
        }
        let mut wanted = query.iter();
        let mut end = start;
        let mut matched = true;
        for c in text[start..].chars() {
            let mut lower = c.to_lowercase();
            let all = lower.all(|l| wanted.next() == Some(&l));
            if !all {
                matched = false;
                break;
            }
            end += c.len_utf8();
            if wanted.len() == 0 {
                break;
            }
        }
        if matched && wanted.len() == 0 {
            out.push(start..end);
            skip_to = end;
        }
    }
    out
}

/// The find field, a one-line input.
pub(crate) fn field<V: 'static>(cx: &mut Context<V>) -> Entity<Input> {
    cx.new(|cx| {
        let mut input = Input::field("Find", "Find", content(0.35), cx);
        input.set_undoable();
        input
    })
}

/// The bar: the field, where the current match sits among them all, the
/// previous and next arrows and close.
pub(crate) fn bar<V: Render>(
    field: &Entity<Input>,
    current: Option<usize>,
    count: usize,
    searched: bool,
    cx: &mut Context<V>,
    step: impl Fn(&mut V, bool, &mut Context<V>) + Clone + 'static,
    close: impl Fn(&mut V, &mut gpui::Window, &mut Context<V>) + 'static,
) -> AnyElement {
    let status: SharedString = match (searched, count) {
        (false, _) => "".into(),
        (true, 0) => "No results".into(),
        (true, count) => format!("{} of {count}", current.map_or(0, |i| i + 1)).into(),
    };
    let previous = step.clone();
    div()
        .key_context(BAR_CONTEXT)
        .h(px(30.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(4.))
        .pl(px(8.))
        .pr(px(4.))
        .rounded_md()
        .border_1()
        .border_color(content(0.12))
        .bg(content(0.04))
        .child(icon("search", 12.).text_color(content(0.45)))
        .child(div().flex_1().min_w_0().child(field.clone()))
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(11.))
                .text_color(if searched && count == 0 {
                    gpui::rgb(0xE06C75).into()
                } else {
                    content(0.45)
                })
                .child(status),
        )
        .child(
            icon_button_enabled(
                "mongster-find-previous",
                "Previous match",
                "chevron-up",
                count > 0,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| previous(this, true, cx)),
            ),
        )
        .child(
            icon_button_enabled(
                "mongster-find-next",
                "Next match",
                "chevron-down",
                count > 0,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| step(this, false, cx)),
            ),
        )
        .child(
            icon_button("mongster-find-close", "Close", "x").on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| close(this, window, cx)),
            ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::find_all;

    #[test]
    fn finds_every_match_ignoring_case() {
        assert_eq!(find_all("Ana ana ANA", "ana"), vec![0..3, 4..7, 8..11]);
        assert_eq!(find_all("Lucía LUCÍA", "lucía"), vec![0..6, 7..13]);
        assert!(find_all("abc", "").is_empty());
        assert!(find_all("abc", "abcd").is_empty());
    }
}
