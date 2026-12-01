//! The small name dialogs of the connections tree: Create Database (MongoDB
//! makes a database with its first collection, so it asks for both), Create
//! Collection and Rename Collection.
use crate::input::{Input, Submitted};
use crate::modal;
use crate::theme::*;
use gpui::{
    Context, Entity, EventEmitter, Focusable, Render, Subscription, Window, div, prelude::*, px,
    rgb,
};

const ERROR: u32 = 0xE06C75;

/// What the dialog names.
#[derive(Clone)]
pub(crate) enum NameKind {
    CreateDatabase,
    CreateCollection {
        database: String,
    },
    RenameCollection {
        database: String,
        collection: String,
    },
}

pub(crate) enum DatabaseEvent {
    /// Create `collection` in `database`, making the database if it is new.
    Create {
        database: String,
        collection: String,
    },
    Rename {
        database: String,
        from: String,
        to: String,
    },
    Dismiss,
}

impl EventEmitter<DatabaseEvent> for DatabaseDialog {}

pub(crate) struct DatabaseDialog {
    kind: NameKind,
    /// The database name, only when the dialog creates one.
    database: Option<Entity<Input>>,
    collection: Entity<Input>,
    error: Option<String>,
    /// Set while the server creates it.
    busy: bool,
    _subscriptions: Vec<Subscription>,
}

impl DatabaseDialog {
    pub(crate) fn new(kind: NameKind, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let database = matches!(kind, NameKind::CreateDatabase).then(|| {
            cx.new(|cx| {
                let mut input = Input::field("Database name", "Database name", content(0.35), cx);
                input.set_undoable();
                input
            })
        });
        let current = match &kind {
            NameKind::RenameCollection { collection, .. } => collection.clone(),
            _ => String::new(),
        };
        let collection = cx.new(|cx| {
            let mut input = Input::field("Collection name", "Collection name", content(0.35), cx);
            input.set_text(current, cx);
            input.set_undoable();
            input
        });
        let first = database.clone().unwrap_or_else(|| collection.clone());
        window.focus(&first.focus_handle(cx), cx);
        let mut subscriptions =
            vec![cx.subscribe(&collection, |this, _, _: &Submitted, cx| this.create(cx))];
        if let Some(database) = &database {
            subscriptions
                .push(cx.subscribe(database, |this, _, _: &Submitted, cx| this.create(cx)));
        }
        Self {
            kind,
            database,
            collection,
            error: None,
            busy: false,
            _subscriptions: subscriptions,
        }
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let collection = self.collection.read(cx).content.trim().to_owned();
        let event = match &self.kind {
            NameKind::CreateDatabase => {
                let database = self
                    .database
                    .as_ref()
                    .map(|input| input.read(cx).content.trim().to_owned())
                    .unwrap_or_default();
                check_database(&database)
                    .and_then(|_| check_collection(&collection))
                    .map(|_| DatabaseEvent::Create {
                        database,
                        collection,
                    })
            }
            NameKind::CreateCollection { database } => {
                check_collection(&collection).map(|_| DatabaseEvent::Create {
                    database: database.clone(),
                    collection,
                })
            }
            NameKind::RenameCollection {
                database,
                collection: from,
            } => check_collection(&collection).and_then(|_| {
                if &collection == from {
                    Err("Type the collection's new name.".to_owned())
                } else {
                    Ok(DatabaseEvent::Rename {
                        database: database.clone(),
                        from: from.clone(),
                        to: collection,
                    })
                }
            }),
        };
        match event {
            Ok(event) => {
                self.busy = true;
                self.error = None;
                cx.emit(event);
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    /// The server refused it: say why and let the user change the names.
    pub(crate) fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(error);
        cx.notify();
    }
}

/// MongoDB's rules for a database name.
fn check_database(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("The database needs a name.".to_owned());
    }
    if name.len() >= 64 {
        return Err("A database name must be shorter than 64 bytes.".to_owned());
    }
    if let Some(bad) = name
        .chars()
        .find(|c| r#"/\. "$*<>:|?"#.contains(*c) || *c == '\0')
    {
        return Err(format!("A database name cannot contain '{bad}'."));
    }
    Ok(())
}

/// MongoDB's rules for a collection name.
fn check_collection(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("The first collection needs a name.".to_owned());
    }
    if name.starts_with("system.") {
        return Err("Collection names starting with 'system.' are the server's own.".to_owned());
    }
    if name.contains('$') || name.contains('\0') {
        return Err("A collection name cannot contain '$'.".to_owned());
    }
    Ok(())
}

impl Render for DatabaseDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label: &'static str, input: Entity<Input>| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.6))
                        .child(label),
                )
                .child(
                    div()
                        .h(px(32.))
                        .px(px(10.))
                        .rounded_md()
                        .border_1()
                        .border_color(content(0.12))
                        .bg(content(0.04))
                        .flex()
                        .items_center()
                        .child(input),
                )
        };
        let (title, action, busy, hint, context) = match &self.kind {
            NameKind::CreateDatabase => (
                "Create Database",
                "Create Database",
                "Creating…",
                Some("MongoDB creates a database with its first collection."),
                None,
            ),
            NameKind::CreateCollection { database } => (
                "Create Collection",
                "Create Collection",
                "Creating…",
                None,
                Some(database.clone()),
            ),
            NameKind::RenameCollection {
                database,
                collection,
            } => (
                "Rename Collection",
                "Rename",
                "Renaming…",
                Some("Queries and indexes keep working; open tabs of the old name close."),
                Some(format!("{database}.{collection}")),
            ),
        };
        modal::card().w(px(420.)).child(
            modal::card_body()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .child(modal::title(title))
                        .when_some(context, |d, context| {
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(content(0.45))
                                    .child(context),
                            )
                        }),
                )
                .when_some(self.database.clone(), |d, database| {
                    d.child(field("Database name", database))
                })
                .child(field("Collection name", self.collection.clone()))
                .when_some(hint, |d, hint| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .text_color(content(0.45))
                            .child(hint),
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
                        .child(
                            modal::ghost_button("mongster-database-cancel", "Cancel")
                                .cursor_pointer()
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(DatabaseEvent::Dismiss)),
                                ),
                        )
                        .child(
                            modal::primary_button(
                                "mongster-database-create",
                                if self.busy { busy } else { action },
                            )
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.create(cx))),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{check_collection, check_database};

    #[test]
    fn names_follow_mongodb_rules() {
        assert!(check_database("shop").is_ok());
        assert!(check_database("").is_err());
        assert!(check_database("a.b").is_err());
        assert!(check_database("a b").is_err());
        assert!(check_database(&"x".repeat(64)).is_err());
        assert!(check_collection("orders").is_ok());
        assert!(check_collection("a.b").is_ok());
        assert!(check_collection("system.users").is_err());
        assert!(check_collection("a$b").is_err());
        assert!(check_collection("").is_err());
    }
}
