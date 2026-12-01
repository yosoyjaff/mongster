//! Completions for the query inputs, the way the classic shell and Compass's
//! query bar offer them:
//!
//! - after `db.`, the database's collections and methods;
//! - after a collection or a call, the collection's or the cursor's methods;
//! - inside `getCollection('`, the collection names;
//! - inside an object, the fields the loaded documents hold and the query
//!   operators where a key goes, and the shell's helpers where a value goes.
use crate::editor_analysis::Completion;
use std::cell::RefCell;
use std::rc::Rc;

/// What the completions draw on: the database's collections and the fields
/// of the documents on screen.
#[derive(Default)]
pub(crate) struct Vocabulary {
    pub collections: Vec<String>,
    pub fields: Vec<String>,
    /// The fields a sample of the collection holds, the most common first,
    /// each with its usual type and how often it appears.
    pub sampled: Vec<(String, String)>,
    /// The type each field of the documents on screen first has.
    pub types: std::collections::HashMap<String, &'static str>,
}

impl Vocabulary {
    /// A field's usual type: the sample's, else the page's.
    fn type_of(&self, field: &str) -> Option<&str> {
        self.sampled
            .iter()
            .find(|(name, _)| name == field)
            .and_then(|(_, detail)| detail.split(" · ").next())
            .or_else(|| self.types.get(field).copied())
    }
}

/// What follows a field's name when it is taken: the colon and a value of
/// the field's type, with where the caret lands in it.
fn value_after_key(kind: Option<&str>) -> (&'static str, usize) {
    match kind {
        Some("String") => (": \"\"", 3),
        Some("Date") => (": ISODate(\"\")", 11),
        Some("ObjectId") => (": ObjectId(\"\")", 12),
        Some("Object") => (": {}", 3),
        _ => (": ", 2),
    }
}

/// A value of `kind` for an operator's argument, with the caret's place.
fn typed_value(kind: Option<&str>) -> (&'static str, usize) {
    match kind {
        Some("String") => ("\"\"", 1),
        Some("Date") => ("ISODate(\"\")", 9),
        Some("ObjectId") => ("ObjectId(\"\")", 10),
        _ => ("", 0),
    }
}

/// What an operator takes when it is chosen, with the caret's place:
/// a comparison a value of the field's type, `$in` an array, `$or` a list
/// of conditions, and so on.
fn operator_insert(operator: &str, field: Option<&str>) -> (String, usize) {
    let fixed = |tail: &str, caret: usize| {
        let text = format!("{operator}: {tail}");
        let at = operator.len() + 2 + caret;
        (text, at)
    };
    match operator {
        "$and" | "$or" | "$nor" => fixed("[{}]", 2),
        "$not" | "$expr" | "$elemMatch" => fixed("{}", 1),
        "$in" | "$nin" | "$all" => fixed("[]", 1),
        "$exists" => fixed("true", 4),
        "$type" | "$regex" | "$options" => fixed("\"\"", 1),
        "$text" => fixed("{ $search: \"\" }", 12),
        "$eq" | "$ne" | "$gt" | "$gte" | "$lt" | "$lte" => {
            let (value, caret) = typed_value(field);
            fixed(value, caret)
        }
        _ => fixed("", 0),
    }
}

/// The field whose object the caret is in: `createdAt` in
/// `{ createdAt: { $gt`, quotes taken off.
fn enclosing_key(before: &str) -> Option<String> {
    let mut depth = 0usize;
    let mut open = None;
    for (index, c) in before.char_indices().rev() {
        match c {
            '}' | ']' => depth += 1,
            '{' | '[' if depth > 0 => depth -= 1,
            '{' => {
                open = Some(index);
                break;
            }
            '[' => return None,
            _ => {}
        }
    }
    let head = before[..open?].trim_end().strip_suffix(':')?.trim_end();
    let key: String = head
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | '\'' | '"'))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let key = key.trim_matches(['\'', '"']);
    (!key.is_empty()).then(|| key.to_owned())
}

pub(crate) type SharedVocabulary = Rc<RefCell<Vocabulary>>;

const DB_METHODS: &[(&str, &str, usize)] = &[
    ("getCollection('')", "collection", 15),
    ("getCollectionNames()", "array", 20),
    ("getCollectionInfos()", "array", 20),
    ("createCollection('')", "command", 18),
    ("runCommand({})", "command", 12),
    ("stats()", "document", 7),
    ("getName()", "string", 9),
];

const COLLECTION_METHODS: &[(&str, &str, usize)] = &[
    ("find({})", "cursor", 6),
    ("findOne({})", "document", 9),
    ("aggregate([])", "cursor", 11),
    ("countDocuments({})", "number", 16),
    ("estimatedDocumentCount()", "number", 24),
    ("distinct('')", "array", 10),
    ("insertOne({})", "write", 11),
    ("insertMany([])", "write", 12),
    ("updateOne({}, {})", "write", 11),
    ("updateMany({}, {})", "write", 12),
    ("replaceOne({}, {})", "write", 12),
    ("deleteOne({})", "write", 11),
    ("deleteMany({})", "write", 12),
    ("createIndex({})", "index", 13),
    ("getIndexes()", "array", 12),
    ("dropIndex('')", "index", 11),
    ("drop()", "command", 6),
];

const CURSOR_METHODS: &[(&str, &str, usize)] = &[
    ("sort({})", "cursor", 6),
    ("limit()", "cursor", 6),
    ("skip()", "cursor", 5),
    ("projection({})", "cursor", 12),
    ("count()", "number", 7),
    ("pretty()", "cursor", 8),
    ("explain()", "document", 9),
    ("toArray()", "array", 9),
];

const KEY_OPERATORS: &[(&str, &str)] = &[
    ("$and", "logical"),
    ("$or", "logical"),
    ("$nor", "logical"),
    ("$not", "logical"),
    ("$eq", "comparison"),
    ("$ne", "comparison"),
    ("$gt", "comparison"),
    ("$gte", "comparison"),
    ("$lt", "comparison"),
    ("$lte", "comparison"),
    ("$in", "comparison"),
    ("$nin", "comparison"),
    ("$exists", "element"),
    ("$type", "element"),
    ("$regex", "evaluation"),
    ("$options", "evaluation"),
    ("$expr", "evaluation"),
    ("$text", "evaluation"),
    ("$all", "array"),
    ("$elemMatch", "array"),
    ("$size", "array"),
];

const VALUE_HELPERS: &[(&str, &str, usize)] = &[
    ("ObjectId('')", "ObjectId", 10),
    ("ISODate('')", "Date", 9),
    ("NumberLong()", "Int64", 11),
    ("NumberDecimal('')", "Decimal128", 15),
    ("true", "Boolean", 4),
    ("false", "Boolean", 5),
    ("null", "Null", 4),
];

/// The completions at `at` in `text`. `shell` is Mongster's shell line;
/// otherwise the text is a query object, as Compass types it.
pub(crate) fn complete(
    vocabulary: &Vocabulary,
    text: &str,
    at: usize,
    shell: bool,
) -> Vec<Completion> {
    let at = at.min(text.len());
    let before = &text[..at];
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '$'))
        .last()
        .map_or(at, |(index, _)| index);
    let prefix = &text[start..at];
    let preceding = before[..start].chars().next_back();
    let option = |label: &str, detail: &str, insert: &str, cursor: usize| Completion {
        label: label.to_owned(),
        detail: detail.to_owned(),
        kind: String::new(),
        from: start,
        to: at,
        insert: insert.to_owned(),
        cursor,
    };
    let matching = |candidate: &str| {
        let candidate = candidate.to_lowercase();
        candidate.starts_with(&prefix.to_lowercase()) && candidate != prefix.to_lowercase()
    };
    let mut out = Vec::new();

    // A collection's name inside `getCollection('`.
    if shell
        && let Some(open) = before.rfind("getCollection(")
        && let Some(quote) = before[open..].find(['\'', '"'])
        && !before[open + quote + 1..].contains(['\'', '"', ')'])
    {
        let from = open + quote + 1;
        let typed = &before[from..];
        for name in &vocabulary.collections {
            if name.to_lowercase().starts_with(&typed.to_lowercase()) {
                out.push(Completion {
                    from,
                    ..option(name, "collection", name, name.len())
                });
            }
        }
        return out;
    }

    // Methods follow a `.` only outside every object and array: inside
    // `find({ … })` only fields and values go, so `.find` there is no call.
    if shell && preceding == Some('.') && nesting(&before[..start]) == 0 {
        let receiver = &before[..start - 1];
        if receiver.trim_end().ends_with("db")
            && !receiver
                .trim_end()
                .trim_end_matches("db")
                .ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.')
        {
            for name in &vocabulary.collections {
                let insert = format!("getCollection('{name}')");
                if matching(name) || prefix.is_empty() {
                    out.push(option(name, "collection", &insert, insert.len()));
                }
            }
            push_methods(&mut out, DB_METHODS, &matching, prefix, &option);
        } else if matches!(last_call(receiver), Some(name) if is_cursor(name)) {
            push_methods(&mut out, CURSOR_METHODS, &matching, prefix, &option);
        } else {
            push_methods(&mut out, COLLECTION_METHODS, &matching, prefix, &option);
        }
        return out;
    }

    let depth = object_depth(before) + usize::from(!shell && !text.trim_start().starts_with('{'));
    if depth == 0 {
        if shell && !prefix.is_empty() && matching("db") {
            out.push(option("db", "database", "db", 2));
        }
        return out;
    }
    let previous = before[..start].trim_end().chars().next_back();
    let key_position = matches!(previous, None | Some('{') | Some(','));
    // A colon already there (a key being renamed) is not added again.
    let colon_follows = text[at..]
        .trim_start_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$'))
        .trim_start()
        .starts_with(':');
    if key_position {
        if !prefix.starts_with('$') {
            // The sample's fields, the most common first, then any the page
            // on screen holds that the sample missed.
            let sampled = vocabulary
                .sampled
                .iter()
                .map(|(field, detail)| (field, detail.as_str()));
            let shown = vocabulary
                .fields
                .iter()
                .filter(|field| !vocabulary.sampled.iter().any(|(name, _)| name == *field))
                .map(|field| (field, "field"));
            for (field, detail) in sampled.chain(shown) {
                // A whole name typed still offers itself while its colon
                // and value are missing, so Tab finishes it.
                if matching(field) || prefix.is_empty() || (*field == prefix && !colon_follows) {
                    let mut insert = if field.contains('.') {
                        format!("'{field}'")
                    } else {
                        field.clone()
                    };
                    let mut caret = insert.len();
                    if !colon_follows {
                        let (tail, at) = value_after_key(vocabulary.type_of(field));
                        caret += at;
                        insert.push_str(tail);
                    }
                    out.push(option(field, detail, &insert, caret));
                }
            }
        }
        if prefix.starts_with('$') || !prefix.is_empty() {
            let field = enclosing_key(&before[..start]);
            let kind = field.as_deref().and_then(|field| vocabulary.type_of(field));
            for (operator, detail) in KEY_OPERATORS {
                if matching(operator) || (*operator == prefix && !colon_follows) {
                    let (insert, caret) = if colon_follows {
                        (operator.to_string(), operator.len())
                    } else {
                        operator_insert(operator, kind)
                    };
                    out.push(option(operator, detail, &insert, caret));
                }
            }
        }
    } else if matches!(previous, Some(':') | Some('[')) && !prefix.is_empty() {
        push_methods(&mut out, VALUE_HELPERS, &matching, prefix, &option);
    }
    out.truncate(50);
    out
}

fn push_methods(
    out: &mut Vec<Completion>,
    methods: &[(&str, &str, usize)],
    matching: &impl Fn(&str) -> bool,
    prefix: &str,
    option: &impl Fn(&str, &str, &str, usize) -> Completion,
) {
    for (insert, detail, cursor) in methods {
        let name = insert.split('(').next().unwrap_or(insert);
        if prefix.is_empty() || matching(name) {
            out.push(option(name, detail, insert, *cursor));
        }
    }
}

/// Whether a call returns a cursor, so a cursor's methods follow it.
fn is_cursor(name: &str) -> bool {
    matches!(
        name,
        "find" | "sort" | "limit" | "skip" | "projection" | "aggregate" | "pretty"
    )
}

/// The name of the call that ends `text`: `find` in `db.users.find({})`.
fn last_call(text: &str) -> Option<&str> {
    let text = text.trim_end();
    if !text.ends_with(')') {
        return None;
    }
    let mut depth = 0usize;
    let mut open = None;
    for (index, c) in text.char_indices().rev() {
        match c {
            ')' | '}' | ']' => depth += 1,
            '(' | '{' | '[' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    open = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let head = &text[..open?];
    let name_start = head
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
        .last()
        .map_or(head.len(), |(index, _)| index);
    Some(&head[name_start..])
}

/// How many objects and arrays are open at the end of `text`, outside
/// strings.
fn nesting(text: &str) -> usize {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in text.chars() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' => quote = Some(c),
            '{' | '[' => depth += 1,
            '}' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

/// How many objects are open at the end of `text`, outside strings.
fn object_depth(text: &str) -> usize {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in text.chars() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' => quote = Some(c),
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

/// The dotted field paths of documents, nested objects two levels deep, in
/// the order they first appear.
pub(crate) fn field_paths(documents: &[mongodb::bson::Document]) -> Vec<String> {
    fn walk(document: &mongodb::bson::Document, prefix: &str, depth: usize, out: &mut Vec<String>) {
        for (key, value) in document {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            if !out.contains(&path) {
                out.push(path.clone());
            }
            if depth < 2
                && let mongodb::bson::Bson::Document(inner) = value
            {
                walk(inner, &path, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    for document in documents {
        walk(document, "", 0, &mut out);
    }
    out
}

/// The type each dotted field path first has in `documents`, as
/// [`field_paths`] walks them.
pub(crate) fn field_types(
    documents: &[mongodb::bson::Document],
) -> std::collections::HashMap<String, &'static str> {
    fn walk(
        document: &mongodb::bson::Document,
        prefix: &str,
        depth: usize,
        out: &mut std::collections::HashMap<String, &'static str>,
    ) {
        for (key, value) in document {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            out.entry(path.clone())
                .or_insert_with(|| super::bson_view::type_name(value));
            if depth < 2
                && let mongodb::bson::Bson::Document(inner) = value
            {
                walk(inner, &path, depth + 1, out);
            }
        }
    }
    let mut out = std::collections::HashMap::new();
    for document in documents {
        walk(document, "", 0, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vocabulary() -> Vocabulary {
        Vocabulary {
            collections: vec!["users".into(), "orders".into()],
            fields: vec!["name".into(), "age".into(), "address.city".into()],
            sampled: vec![("createdAt".into(), "Date · 100%".into())],
            types: [("name".to_owned(), "String"), ("age".to_owned(), "Int32")]
                .into_iter()
                .collect(),
        }
    }

    /// The text and caret after taking the first completion offered.
    fn take(text: &str, shell: bool) -> String {
        let option = complete(&vocabulary(), text, text.len(), shell)
            .into_iter()
            .next()
            .expect("a completion");
        let mut out = format!("{}{}", &text[..option.from], option.insert);
        out.insert(option.from + option.cursor, '|');
        out
    }

    #[test]
    fn a_taken_field_gets_a_colon_and_a_value_of_its_type() {
        assert_eq!(take("{ na", false), r#"{ name: "|""#);
        assert_eq!(take("{ ag", false), "{ age: |");
        assert_eq!(take("{ crea", false), r#"{ createdAt: ISODate("|")"#);
        assert_eq!(
            take("db.getCollection('users').find({ na", true),
            r#"db.getCollection('users').find({ name: "|""#
        );
    }

    #[test]
    fn a_taken_operator_gets_what_it_takes() {
        assert_eq!(
            take("{ createdAt: { $gt", false),
            r#"{ createdAt: { $gt: ISODate("|")"#
        );
        assert_eq!(take("{ age: { $i", false), "{ age: { $in: [|]");
        assert_eq!(take("{ $o", false), "{ $or: [{|}]");
        assert_eq!(take("{ name: { $ex", false), "{ name: { $exists: true|");
    }

    #[test]
    fn a_whole_name_typed_is_finished_by_tab() {
        assert_eq!(take("{ name", false), r#"{ name: "|""#);
        assert_eq!(take("{ age: { $in", false), "{ age: { $in: [|]");
    }

    #[test]
    fn a_colon_already_there_is_not_doubled() {
        let text = "{ na: 1 }";
        let option = complete(&vocabulary(), text, 4, false)
            .into_iter()
            .next()
            .expect("a completion");
        assert_eq!(option.insert, "name");
    }

    fn labels(text: &str, shell: bool) -> Vec<String> {
        complete(&vocabulary(), text, text.len(), shell)
            .into_iter()
            .map(|c| c.label)
            .collect()
    }

    #[test]
    fn offers_collections_and_methods_after_db() {
        let found = labels("db.us", true);
        assert_eq!(found, vec!["users"]);
        assert!(labels("db.", true).contains(&"getCollection".to_owned()));
    }

    #[test]
    fn offers_cursor_methods_after_find() {
        let found = labels("db.getCollection('users').find({}).so", true);
        assert_eq!(found, vec!["sort"]);
        assert!(labels("db.getCollection('users').fi", true).contains(&"find".to_owned()));
    }

    #[test]
    fn offers_fields_and_operators_inside_an_object() {
        assert_eq!(
            labels("db.getCollection('users').find({ na", true),
            vec!["name"]
        );
        assert_eq!(labels("{ age: { $g", false), vec!["$gt", "$gte"]);
        assert_eq!(labels("{ _id: Obj", false), vec!["ObjectId"]);
        assert_eq!(labels("addr", false), vec!["address.city"]);
    }

    #[test]
    fn offers_no_methods_inside_an_object() {
        assert!(labels("db.getCollection('orders').find({.f", true).is_empty());
        assert!(labels("db.getCollection('orders').aggregate([.f", true).is_empty());
        assert_eq!(
            labels("db.getCollection('orders').find({ a: 1 }).so", true),
            vec!["sort"]
        );
    }

    #[test]
    fn offers_names_inside_get_collection() {
        assert_eq!(labels("db.getCollection('or", true), vec!["orders"]);
    }
}
