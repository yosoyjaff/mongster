//! The open connections, kept app-wide rather than in a window, so every
//! window of the app shares the same servers.
use gpui::Global;
use std::collections::HashMap;
use std::sync::Mutex;

/// The live connections and the databases each server holds.
#[derive(Default)]
pub(crate) struct LiveState {
    pub clients: Mutex<HashMap<String, mongodb::Client>>,
    pub databases: Mutex<HashMap<String, Vec<String>>>,
}

impl Global for LiveState {}

impl LiveState {
    /// The client of a server, if it is still connected.
    pub(crate) fn client(&self, id: &str) -> Option<mongodb::Client> {
        self.clients.lock().ok()?.get(id).cloned()
    }

    /// The databases of a server, if they have been read.
    pub(crate) fn databases(&self, id: &str) -> Option<Vec<String>> {
        self.databases.lock().ok()?.get(id).cloned()
    }

    pub(crate) fn connect(&self, id: &str, client: mongodb::Client, databases: Vec<String>) {
        if let Ok(mut clients) = self.clients.lock() {
            clients.insert(id.to_owned(), client);
        }
        if let Ok(mut list) = self.databases.lock() {
            list.insert(id.to_owned(), databases);
        }
    }

    /// Drops a server's client and databases.
    pub(crate) fn forget(&self, id: &str) {
        if let Ok(mut clients) = self.clients.lock() {
            clients.remove(id);
        }
        if let Ok(mut databases) = self.databases.lock() {
            databases.remove(id);
        }
    }
}
