//! Mongster's log: what every tab ran against the server, with the time it
//! took and the errors it got, as the old Logs panel kept it.
use gpui::{App, Global, SharedString};
use std::collections::VecDeque;

/// How many lines the log keeps.
const LIMIT: usize = 500;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Level {
    Info,
    Error,
}

#[derive(Clone)]
pub(crate) struct Entry {
    pub time: SharedString,
    pub level: Level,
    pub message: SharedString,
}

#[derive(Default)]
pub(crate) struct Log(pub VecDeque<Entry>);

impl Global for Log {}

/// Adds a line to the log, stamped with the local time.
pub(crate) fn log(cx: &mut App, level: Level, message: impl Into<SharedString>) {
    let time = chrono::Local::now().format("%H:%M:%S").to_string();
    let log = cx.default_global::<Log>();
    if log.0.len() == LIMIT {
        log.0.pop_front();
    }
    log.0.push_back(Entry {
        time: time.into(),
        level,
        message: message.into(),
    });
    cx.refresh_windows();
}
