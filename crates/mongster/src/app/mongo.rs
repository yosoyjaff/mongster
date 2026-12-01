//! The MongoDB driver, behind a small service layer.
//!
//! The driver is async-only, so every call goes through one Tokio runtime
//! that the shell drives from GPUI's background executor.
use mongodb::Client;
use mongodb::options::ClientOptions;
use std::sync::OnceLock;

/// How long a connection waits for its server, unless the connection
/// string sets `serverSelectionTimeoutMS` or `connectTimeoutMS`.
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// The one runtime the driver runs on.
pub(crate) fn runtime() -> Result<&'static tokio::runtime::Runtime, String> {
    static RUNTIME: OnceLock<Result<tokio::runtime::Runtime, String>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| tokio::runtime::Runtime::new().map_err(|error| error.to_string()))
        .as_ref()
        .map_err(|error| error.clone())
}

/// Connects to a server and reads the databases it holds.
/// A connection that failed: one readable sentence for the window, and the
/// driver's full error for the log.
pub(crate) struct ConnectError {
    pub summary: String,
    pub detail: String,
}

/// `password` travels as the driver's credential, never inside the
/// connection string, so it shows up in no URI the app keeps or logs.
pub(crate) fn connect(
    databases: &str,
    password: Option<zeroize::Zeroizing<String>>,
) -> Result<(Client, Vec<String>), ConnectError> {
    let runtime = runtime().map_err(|error| ConnectError {
        summary: error.clone(),
        detail: error,
    })?;
    runtime.block_on(async {
        let mut options = ClientOptions::parse(databases).await.map_err(|error| {
            let detail = error.to_string();
            ConnectError {
                summary: format!("Invalid connection string: {}", first_line(&detail)),
                detail,
            }
        })?;
        if let (Some(password), Some(credential)) = (password, options.credential.as_mut()) {
            credential.password = Some(password.as_str().to_owned());
        }
        let hosts = options
            .hosts
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        // The profile's own appName wins; otherwise the server sees Mongster.
        if options.app_name.is_none() {
            options.app_name = Some("Mongster".to_owned());
        }
        // The driver waits 30 seconds for an unreachable server; a window
        // reports it sooner, unless the connection string asks otherwise.
        if options.server_selection_timeout.is_none() {
            options.server_selection_timeout = Some(CONNECT_TIMEOUT);
        }
        if options.connect_timeout.is_none() {
            options.connect_timeout = Some(CONNECT_TIMEOUT);
        }
        let timeout = options
            .server_selection_timeout
            .unwrap_or(CONNECT_TIMEOUT)
            .as_secs();
        let failed = |error: mongodb::error::Error| {
            let detail = error.to_string();
            ConnectError {
                summary: describe(&detail, &hosts, timeout),
                detail,
            }
        };
        let client = Client::with_options(options).map_err(failed)?;
        let names = client.list_database_names().await.map_err(failed)?;
        Ok((client, names))
    })
}

/// One sentence for a connection error, from the driver's message, which
/// nests every server's error inside a topology dump.
fn describe(detail: &str, hosts: &str, timeout: u64) -> String {
    let lower = detail.to_lowercase();
    if lower.contains("connection refused") {
        format!("Cannot connect to {hosts}: the connection was refused. Is MongoDB running there?")
    } else if lower.contains("authentication failed") || lower.contains("auth error") {
        "Authentication failed: check the username, password and authentication database."
            .to_owned()
    } else if lower.contains("failed to lookup address")
        || lower.contains("name or service not known")
        || lower.contains("no such host")
        || lower.contains("dns")
    {
        format!("Cannot resolve {hosts}: check the host name.")
    } else if lower.contains("certificate") || lower.contains("tls") || lower.contains("ssl") {
        format!("The TLS connection to {hosts} failed: check the TLS options.")
    } else if lower.contains("timed out") || lower.contains("server selection timeout") {
        format!("No server answered at {hosts} within {timeout} seconds.")
    } else {
        first_line(detail)
    }
}

/// The message's first line, cut to a length a dialog can show.
fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    match line.char_indices().nth(240) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line.to_owned(),
    }
}

/// One row of a server's databases table, as Compass shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DatabaseInfo {
    pub name: String,
    /// What the database takes on disk, data and indexes (`storageSize` +
    /// `indexSize`, Compass's "Storage size").
    pub storage_size: u64,
    pub collections: u64,
    pub indexes: u64,
}

/// Every database of the server with its size and counts. A database the
/// user may not run `dbStats` on still gets its row, without numbers.
pub(crate) fn database_overview(client: &Client) -> Result<Vec<DatabaseInfo>, String> {
    use mongodb::bson::{Bson, Document, doc};
    let number = |document: &Document, key: &str| match document.get(key) {
        Some(Bson::Int32(n)) => (*n).max(0) as u64,
        Some(Bson::Int64(n)) => (*n).max(0) as u64,
        Some(Bson::Double(n)) => n.max(0.) as u64,
        _ => 0,
    };
    let runtime = runtime()?;
    runtime.block_on(async {
        let names = client
            .list_database_names()
            .await
            .map_err(|error| error.to_string())?;
        let mut rows = Vec::with_capacity(names.len());
        for name in names {
            let stats = client
                .database(&name)
                .run_command(doc! { "dbStats": 1 })
                .await
                .unwrap_or_default();
            rows.push(DatabaseInfo {
                storage_size: number(&stats, "storageSize") + number(&stats, "indexSize"),
                collections: number(&stats, "collections"),
                indexes: number(&stats, "indexes"),
                name,
            });
        }
        Ok(rows)
    })
}

/// Creates a database: MongoDB makes one with its first collection.
pub(crate) fn create_database(
    client: &Client,
    database: &str,
    collection: &str,
) -> Result<(), String> {
    let runtime = runtime()?;
    runtime.block_on(async {
        client
            .database(database)
            .create_collection(collection)
            .await
            .map_err(|error| error.to_string())
    })
}

/// Drops a collection with its documents and indexes.
pub(crate) fn drop_collection(
    client: &Client,
    database: &str,
    collection: &str,
) -> Result<(), String> {
    let runtime = runtime()?;
    runtime.block_on(async {
        client
            .database(database)
            .collection::<mongodb::bson::Document>(collection)
            .drop()
            .await
            .map_err(|error| error.to_string())
    })
}

/// Drops a database with every collection in it.
pub(crate) fn drop_database(client: &Client, database: &str) -> Result<(), String> {
    let runtime = runtime()?;
    runtime.block_on(async {
        client
            .database(database)
            .drop()
            .await
            .map_err(|error| error.to_string())
    })
}

/// Renames a collection within its database.
pub(crate) fn rename_collection(
    client: &Client,
    database: &str,
    from: &str,
    to: &str,
) -> Result<(), String> {
    let runtime = runtime()?;
    runtime.block_on(async {
        client
            .database("admin")
            .run_command(mongodb::bson::doc! {
                "renameCollection": format!("{database}.{from}"),
                "to": format!("{database}.{to}"),
            })
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    })
}

/// The collections of a database, by name as Robo 3T lists them: the
/// server returns them in no set order.
pub(crate) fn collections(client: &Client, database: &str) -> Result<Vec<String>, String> {
    let runtime = runtime()?;
    runtime.block_on(async {
        let mut names = client
            .database(database)
            .list_collection_names()
            .await
            .map_err(|error| error.to_string())?;
        sort_names(&mut names);
        Ok(names)
    })
}

/// Alphabetical, whatever the case (`Orders` beside `orders_archive`), and
/// steady: names that differ only in case keep one order.
fn sort_names(names: &mut [String]) {
    names.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
}

/// One page of a collection's documents, and how many match in all.
pub(crate) struct Page {
    pub documents: Vec<mongodb::bson::Document>,
    pub total: u64,
    /// How long the server took, as Mongster shows it beside the results.
    pub elapsed: std::time::Duration,
}

/// A find, with every option Compass's query bar sets.
#[derive(Clone, Default)]
pub(crate) struct FindQuery {
    pub filter: mongodb::bson::Document,
    pub projection: Option<mongodb::bson::Document>,
    pub sort: Option<mongodb::bson::Document>,
    pub collation: Option<mongodb::bson::Document>,
    /// An index's keys, or its name.
    pub hint: Option<mongodb::bson::Bson>,
    pub max_time_ms: Option<u64>,
    pub skip: u64,
    pub limit: i64,
}

impl FindQuery {
    fn hint(&self) -> Option<mongodb::options::Hint> {
        match self.hint.clone()? {
            mongodb::bson::Bson::Document(keys) => Some(mongodb::options::Hint::Keys(keys)),
            mongodb::bson::Bson::String(name) => Some(mongodb::options::Hint::Name(name)),
            _ => None,
        }
    }
    fn collation(&self) -> Result<Option<mongodb::options::Collation>, String> {
        self.collation
            .clone()
            .map(|collation| {
                mongodb::bson::from_document(collation)
                    .map_err(|error| format!("Invalid collation: {error}"))
            })
            .transpose()
    }
}

/// Reads one page of a collection, and how many documents match in all.
pub(crate) fn find(
    client: &Client,
    database: &str,
    collection: &str,
    query: FindQuery,
) -> Result<Page, String> {
    let runtime = runtime()?;
    let collation = query.collation()?;
    let hint = query.hint();
    runtime.block_on(async {
        let started = std::time::Instant::now();
        let collection = client
            .database(database)
            .collection::<mongodb::bson::Document>(collection);
        // Without a filter the collection's metadata holds the count; a
        // full count would scan every document of a large collection.
        // A view has no such metadata, so it falls back to counting.
        let estimated = if query.filter.is_empty() {
            collection.estimated_document_count().await.ok()
        } else {
            None
        };
        let total = match estimated {
            Some(total) => total,
            None => {
                let mut count = collection.count_documents(query.filter.clone());
                if let Some(ms) = query.max_time_ms {
                    count = count.max_time(std::time::Duration::from_millis(ms));
                }
                count.await.map_err(|error| error.to_string())?
            }
        };
        let mut find = collection
            .find(query.filter)
            .skip(query.skip)
            .limit(query.limit);
        if let Some(sort) = query.sort {
            find = find.sort(sort);
        }
        if let Some(projection) = query.projection {
            find = find.projection(projection);
        }
        if let Some(collation) = collation {
            find = find.collation(collation);
        }
        if let Some(hint) = hint {
            find = find.hint(hint);
        }
        if let Some(ms) = query.max_time_ms {
            find = find.max_time(std::time::Duration::from_millis(ms));
        }
        let mut cursor = find.await.map_err(|error| error.to_string())?;
        let mut documents = Vec::new();
        while cursor.advance().await.map_err(|error| error.to_string())? {
            documents.push(
                cursor
                    .deserialize_current()
                    .map_err(|error| error.to_string())?,
            );
        }
        Ok(Page {
            documents,
            total,
            elapsed: started.elapsed(),
        })
    })
}

/// The server's plan for a find, with its execution statistics, as
/// Compass's Explain shows it.
pub(crate) fn explain(
    client: &Client,
    database: &str,
    collection: &str,
    query: FindQuery,
) -> Result<mongodb::bson::Document, String> {
    let runtime = runtime()?;
    runtime.block_on(async {
        let mut find = mongodb::bson::doc! {
            "find": collection,
            "filter": query.filter,
            "skip": query.skip as i64,
            "limit": query.limit,
        };
        if let Some(sort) = query.sort {
            find.insert("sort", sort);
        }
        if let Some(projection) = query.projection {
            find.insert("projection", projection);
        }
        if let Some(collation) = query.collation {
            find.insert("collation", collation);
        }
        if let Some(hint) = query.hint {
            find.insert("hint", hint);
        }
        if let Some(ms) = query.max_time_ms {
            find.insert("maxTimeMS", ms as i64);
        }
        client
            .database(database)
            .run_command(mongodb::bson::doc! {
                "explain": find,
                "verbosity": "executionStats",
            })
            .await
            .map_err(|error| error.to_string())
    })
}

/// What a document dialog writes back.
pub(crate) enum Write {
    /// Replaces the document whose `_id` is the given one.
    Replace(mongodb::bson::Bson, mongodb::bson::Document),
    Insert(mongodb::bson::Document),
    /// Deletes the document whose `_id` is the given one.
    Delete(mongodb::bson::Bson),
}

/// Writes one document change to a collection; an insert answers with the
/// new document's `_id`.
pub(crate) fn write(
    client: &Client,
    database: &str,
    collection: &str,
    change: Write,
) -> Result<Option<mongodb::bson::Bson>, String> {
    let runtime = runtime()?;
    runtime.block_on(async {
        let collection = client
            .database(database)
            .collection::<mongodb::bson::Document>(collection);
        let by_id = |id: mongodb::bson::Bson| mongodb::bson::doc! { "_id": id };
        match change {
            Write::Replace(id, document) => {
                let result = collection
                    .replace_one(by_id(id), document)
                    .await
                    .map_err(|error| error.to_string())?;
                if result.matched_count == 0 {
                    return Err("The document is no longer in the collection.".to_owned());
                }
            }
            Write::Insert(document) => {
                // The `_id` the server gave the new document, for the log.
                let result = collection
                    .insert_one(document)
                    .await
                    .map_err(|error| error.to_string())?;
                return Ok(Some(result.inserted_id));
            }
            Write::Delete(id) => {
                collection
                    .delete_one(by_id(id))
                    .await
                    .map_err(|error| error.to_string())?;
            }
        }
        Ok(None)
    })
}

/// The file formats Compass exports to.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ExportFormat {
    Json,
    Csv,
}

impl ExportFormat {
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Csv => "csv",
        }
    }
}

/// Writes every document `query` reaches to `path`, ignoring the pager: a
/// zero limit reads them all. Documents go to the file as the cursor reads
/// them, so a collection of millions never sits in memory. Returns how
/// many it wrote.
pub(crate) fn export(
    client: &Client,
    database: &str,
    collection: &str,
    query: FindQuery,
    format: ExportFormat,
    path: &std::path::Path,
) -> Result<u64, String> {
    use std::io::Write as _;
    let runtime = runtime()?;
    let failed = |error: std::io::Error| format!("{}: {error}", path.display());
    let file = std::fs::File::create(path).map_err(failed)?;
    let mut out = std::io::BufWriter::new(file);
    let count = runtime.block_on(async {
        match format {
            ExportFormat::Json => {
                let mut cursor = export_cursor(client, database, collection, &query).await?;
                out.write_all(b"[").map_err(failed)?;
                let mut count = 0u64;
                while cursor.advance().await.map_err(|error| error.to_string())? {
                    let document: mongodb::bson::Document = cursor
                        .deserialize_current()
                        .map_err(|error| error.to_string())?;
                    let value = mongodb::bson::Bson::Document(document).into_relaxed_extjson();
                    out.write_all(if count == 0 {
                        b"\n  ".as_slice()
                    } else {
                        b",\n  "
                    })
                    .map_err(failed)?;
                    serde_json::to_writer(&mut out, &value).map_err(|error| error.to_string())?;
                    count += 1;
                }
                out.write_all(b"\n]\n").map_err(failed)?;
                Ok::<_, String>(count)
            }
            ExportFormat::Csv => {
                // The columns first, from every document, then the rows.
                let mut columns: Vec<String> = Vec::new();
                let mut known = std::collections::HashSet::new();
                let mut cursor = export_cursor(client, database, collection, &query).await?;
                while cursor.advance().await.map_err(|error| error.to_string())? {
                    let document: mongodb::bson::Document = cursor
                        .deserialize_current()
                        .map_err(|error| error.to_string())?;
                    let mut row = Vec::new();
                    csv_flatten(&document, "", &mut row);
                    for (name, _) in row {
                        if known.insert(name.clone()) {
                            columns.push(name);
                        }
                    }
                }
                let header: Vec<String> = columns
                    .iter()
                    .map(|name| csv_field(&mongodb::bson::Bson::String(name.clone())))
                    .collect();
                writeln!(out, "{}", header.join(",")).map_err(failed)?;
                let mut count = 0u64;
                let mut cursor = export_cursor(client, database, collection, &query).await?;
                while cursor.advance().await.map_err(|error| error.to_string())? {
                    let document: mongodb::bson::Document = cursor
                        .deserialize_current()
                        .map_err(|error| error.to_string())?;
                    let mut row = Vec::new();
                    csv_flatten(&document, "", &mut row);
                    let row: std::collections::HashMap<_, _> = row.into_iter().collect();
                    let line: Vec<String> = columns
                        .iter()
                        .map(|column| row.get(column).map(csv_field).unwrap_or_default())
                        .collect();
                    writeln!(out, "{}", line.join(",")).map_err(failed)?;
                    count += 1;
                }
                Ok(count)
            }
        }
    })?;
    out.flush().map_err(failed)?;
    Ok(count)
}

/// Reads a file Export wrote, or one like it, into documents: JSON as an
/// array or one document per line, in Extended JSON; CSV with a header,
/// dotted columns opening into objects.
pub(crate) fn read_import(path: &std::path::Path) -> Result<Vec<mongodb::bson::Document>, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let csv = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("csv"));
    if csv {
        csv_documents(&text)
    } else {
        json_documents(&text)
    }
}

/// Inserts documents into a collection, a thousand at a time, in order;
/// stops at the first batch the server refuses. Returns how many went in.
pub(crate) fn import(
    client: &Client,
    database: &str,
    collection: &str,
    documents: Vec<mongodb::bson::Document>,
) -> Result<u64, String> {
    let handle = client
        .database(database)
        .collection::<mongodb::bson::Document>(collection);
    runtime()?.block_on(async {
        let mut count = 0u64;
        for batch in documents.chunks(1000) {
            match handle.insert_many(batch.to_vec()).await {
                Ok(done) => count += done.inserted_ids.len() as u64,
                Err(error) => {
                    // Documents written before the failing one stay.
                    let written = match error.kind.as_ref() {
                        // In order: the documents before the first refused one went in.
                        mongodb::error::ErrorKind::InsertMany(failure) => failure
                            .write_errors
                            .as_ref()
                            .and_then(|errors| errors.iter().map(|e| e.index).min())
                            .unwrap_or(0)
                            as u64,
                        _ => 0,
                    };
                    return Err(format!(
                        "Imported {} documents, then: {}",
                        count + written,
                        first_line(&error.to_string())
                    ));
                }
            }
        }
        Ok(count)
    })
}

fn json_documents(text: &str) -> Result<Vec<mongodb::bson::Document>, String> {
    use mongodb::bson::Bson;
    let document = |value: serde_json::Value, at: usize| -> Result<_, String> {
        match Bson::try_from(value) {
            Ok(Bson::Document(document)) => Ok(document),
            Ok(_) => Err(format!("Item {at} is not a document.")),
            Err(error) => Err(format!("Item {at}: {error}")),
        }
    };
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    if trimmed.starts_with('[') {
        let items: Vec<serde_json::Value> =
            serde_json::from_str(trimmed).map_err(|error| format!("Not a JSON array: {error}"))?;
        return items
            .into_iter()
            .enumerate()
            .map(|(index, value)| document(value, index + 1))
            .collect();
    }
    // One document per line, as mongoexport writes them.
    trimmed
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            let value = serde_json::from_str(line)
                .map_err(|error| format!("Line {}: {error}", index + 1))?;
            document(value, index + 1)
        })
        .collect()
}

/// The rows of a CSV file, quotes and all.
fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            (true, '"') => quoted = false,
            (true, c) => field.push(c),
            (false, '"') if field.is_empty() => quoted = true,
            (false, ',') => row.push(std::mem::take(&mut field)),
            (false, '\r') => {}
            (false, '\n') => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            (false, c) => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|row| !(row.len() == 1 && row[0].is_empty()));
    rows
}

fn csv_documents(text: &str) -> Result<Vec<mongodb::bson::Document>, String> {
    let mut rows = csv_rows(text).into_iter();
    let header = rows.next().ok_or("The file is empty.")?;
    rows.map(|row| {
        let mut document = mongodb::bson::Document::new();
        for (column, text) in header.iter().zip(row) {
            // An empty field is a field the document did not have.
            if text.is_empty() {
                continue;
            }
            let value = csv_value(column, &text);
            let mut parts: Vec<&str> = column.split('.').collect();
            let last = parts.pop().unwrap_or_default();
            let mut at = &mut document;
            for part in parts {
                if !matches!(at.get(part), Some(mongodb::bson::Bson::Document(_))) {
                    at.insert(part, mongodb::bson::Document::new());
                }
                at = match at.get_mut(part) {
                    Some(mongodb::bson::Bson::Document(inner)) => inner,
                    _ => unreachable!("just inserted"),
                };
            }
            at.insert(last, value);
        }
        Ok(document)
    })
    .collect()
}

/// A CSV field read back as Export wrote it: an `_id`'s 24 hex digits as
/// an ObjectId, numbers, true and false, dates, and arrays or objects as
/// JSON; anything else is text.
fn csv_value(column: &str, text: &str) -> mongodb::bson::Bson {
    use mongodb::bson::{Bson, DateTime, oid::ObjectId};
    let leaf = column.rsplit('.').next().unwrap_or(column);
    if leaf == "_id"
        && let Ok(id) = ObjectId::parse_str(text)
    {
        return Bson::ObjectId(id);
    }
    if let Ok(n) = text.parse::<i64>() {
        return i32::try_from(n).map_or(Bson::Int64(n), Bson::Int32);
    }
    if let Ok(n) = text.parse::<f64>()
        && n.is_finite()
        && text.chars().any(|c| c.is_ascii_digit())
    {
        return Bson::Double(n);
    }
    match text {
        "true" => return Bson::Boolean(true),
        "false" => return Bson::Boolean(false),
        _ => {}
    }
    if text.len() >= 20
        && text.as_bytes().get(4) == Some(&b'-')
        && let Ok(date) = DateTime::parse_rfc3339_str(text)
    {
        return Bson::DateTime(date);
    }
    if (text.starts_with('[') || text.starts_with('{'))
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(text)
        && let Ok(bson) = Bson::try_from(value)
    {
        return bson;
    }
    Bson::String(text.to_owned())
}

/// The cursor an export reads, with every option of the query.
async fn export_cursor(
    client: &Client,
    database: &str,
    collection: &str,
    query: &FindQuery,
) -> Result<mongodb::Cursor<mongodb::bson::Document>, String> {
    let collation = query.collation()?;
    let handle = client
        .database(database)
        .collection::<mongodb::bson::Document>(collection);
    let mut find = handle.find(query.filter.clone()).skip(query.skip);
    if query.limit > 0 {
        find = find.limit(query.limit);
    }
    if let Some(sort) = query.sort.clone() {
        find = find.sort(sort);
    }
    if let Some(projection) = query.projection.clone() {
        find = find.projection(projection);
    }
    if let Some(collation) = collation {
        find = find.collation(collation);
    }
    if let Some(hint) = query.hint() {
        find = find.hint(hint);
    }
    if let Some(ms) = query.max_time_ms {
        find = find.max_time(std::time::Duration::from_millis(ms));
    }
    find.await.map_err(|error| error.to_string())
}

/// A document's values for CSV: nested objects open into dotted columns,
/// as Compass flattens them.
fn csv_flatten(
    document: &mongodb::bson::Document,
    prefix: &str,
    out: &mut Vec<(String, mongodb::bson::Bson)>,
) {
    for (key, value) in document {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match value {
            mongodb::bson::Bson::Document(inner) if !inner.is_empty() => {
                csv_flatten(inner, &path, out)
            }
            other => out.push((path, other.clone())),
        }
    }
}

/// One CSV field: plain values as text, arrays and the rest as JSON,
/// quoted when they need it.
fn csv_field(value: &mongodb::bson::Bson) -> String {
    use mongodb::bson::Bson;
    let text = match value {
        Bson::String(text) => text.clone(),
        Bson::ObjectId(id) => id.to_hex(),
        Bson::Null => String::new(),
        Bson::Boolean(value) => value.to_string(),
        Bson::Int32(value) => value.to_string(),
        Bson::Int64(value) => value.to_string(),
        Bson::Double(value) => value.to_string(),
        Bson::Decimal128(value) => value.to_string(),
        Bson::DateTime(value) => value
            .try_to_rfc3339_string()
            .unwrap_or_else(|_| value.timestamp_millis().to_string()),
        other => other.clone().into_relaxed_extjson().to_string(),
    };
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

/// How many documents the field sample reads, as Compass's schema sample.
pub(crate) const SAMPLE_SIZE: i64 = 1000;

/// The field paths a random sample of the collection holds, the most
/// common first, each with the type it mostly has and how many of the
/// sampled documents hold it.
pub(crate) fn sample_fields(
    client: &Client,
    database: &str,
    collection: &str,
) -> Result<Vec<(String, String)>, String> {
    use mongodb::bson::{Bson, Document, doc};
    use std::collections::HashMap;
    fn walk(
        document: &Document,
        prefix: &str,
        depth: usize,
        seen: &mut HashMap<String, (usize, HashMap<&'static str, usize>, usize)>,
        order: &mut usize,
    ) {
        for (key, value) in document {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            let entry = seen.entry(path.clone()).or_insert_with(|| {
                *order += 1;
                (0, HashMap::new(), *order)
            });
            entry.0 += 1;
            *entry
                .1
                .entry(super::bson_view::type_name(value))
                .or_default() += 1;
            if depth < 3 {
                match value {
                    Bson::Document(inner) => walk(inner, &path, depth + 1, seen, order),
                    // An array of objects queries by the objects' fields.
                    Bson::Array(items) => {
                        if let Some(Bson::Document(inner)) = items.first() {
                            walk(inner, &path, depth + 1, seen, order);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let runtime = runtime()?;
    let documents: Vec<Document> = runtime.block_on(async {
        let mut cursor = client
            .database(database)
            .collection::<Document>(collection)
            .aggregate([doc! { "$sample": { "size": SAMPLE_SIZE } }])
            .await
            .map_err(|error| error.to_string())?;
        let mut documents = Vec::new();
        while cursor.advance().await.map_err(|error| error.to_string())? {
            documents.push(
                cursor
                    .deserialize_current()
                    .map_err(|error| error.to_string())?,
            );
        }
        Ok::<_, String>(documents)
    })?;
    let mut seen = HashMap::new();
    let mut order = 0;
    for document in &documents {
        walk(document, "", 0, &mut seen, &mut order);
    }
    let total = documents.len().max(1);
    let mut fields: Vec<_> = seen.into_iter().collect();
    // The most common first; among equals, the order they appear in.
    fields.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.1.2.cmp(&b.1.2)));
    Ok(fields
        .into_iter()
        .map(|(path, (count, types, _))| {
            let kind = types
                .into_iter()
                .max_by_key(|(_, n)| *n)
                .map_or("", |(kind, _)| kind);
            let share = (count * 100).div_ceil(total);
            (path, format!("{kind} · {share}%"))
        })
        .collect())
}

/// What the shell line runs, besides a find.
pub(crate) enum Operation {
    Find(FindQuery),
    /// The documents of a pipeline, a page at a time.
    Aggregate {
        pipeline: Vec<mongodb::bson::Document>,
        max_time_ms: Option<u64>,
        skip: u64,
        limit: i64,
    },
    /// How many documents match, as one document: `{ count: n }`.
    Count(FindQuery),
    /// A field's distinct values, one document each: `{ value: … }`.
    Distinct {
        field: String,
        filter: mongodb::bson::Document,
        skip: u64,
        limit: i64,
    },
}

/// Runs what the shell line asks for, as a page of documents.
pub(crate) fn run(
    client: &Client,
    database: &str,
    collection: &str,
    operation: Operation,
) -> Result<Page, String> {
    use mongodb::bson::{Bson, Document, doc};
    let (pipeline, max_time_ms, skip, limit) = match operation {
        Operation::Find(query) => return find(client, database, collection, query),
        Operation::Count(query) => {
            let runtime = runtime()?;
            return runtime.block_on(async {
                let started = std::time::Instant::now();
                let handle = client.database(database).collection::<Document>(collection);
                let hint = query.hint();
                let mut count = handle.count_documents(query.filter);
                if query.skip > 0 {
                    count = count.skip(query.skip);
                }
                if query.limit > 0 {
                    count = count.limit(query.limit as u64);
                }
                if let Some(hint) = hint {
                    count = count.hint(hint);
                }
                if let Some(ms) = query.max_time_ms {
                    count = count.max_time(std::time::Duration::from_millis(ms));
                }
                let n = count.await.map_err(|error| error.to_string())?;
                Ok(Page {
                    documents: vec![doc! { "count": n as i64 }],
                    total: 1,
                    elapsed: started.elapsed(),
                })
            });
        }
        Operation::Distinct {
            field,
            filter,
            skip,
            limit,
        } => {
            let runtime = runtime()?;
            return runtime.block_on(async {
                let started = std::time::Instant::now();
                let values = client
                    .database(database)
                    .collection::<Document>(collection)
                    .distinct(&field, filter)
                    .await
                    .map_err(|error| error.to_string())?;
                let total = values.len() as u64;
                let documents = values
                    .into_iter()
                    .skip(skip as usize)
                    .take(if limit > 0 {
                        limit as usize
                    } else {
                        usize::MAX
                    })
                    .map(|value: Bson| doc! { "value": value })
                    .collect();
                Ok(Page {
                    documents,
                    total,
                    elapsed: started.elapsed(),
                })
            });
        }
        Operation::Aggregate {
            pipeline,
            max_time_ms,
            skip,
            limit,
        } => (pipeline, max_time_ms, skip, limit),
    };
    let runtime = runtime()?;
    runtime.block_on(async {
        let started = std::time::Instant::now();
        let handle = client.database(database).collection::<Document>(collection);
        let max_time = max_time_ms.map(std::time::Duration::from_millis);
        // How many documents the pipeline gives, beside the page of them.
        let mut counting = pipeline.clone();
        counting.push(doc! { "$count": "n" });
        let mut count = handle.aggregate(counting);
        if let Some(max_time) = max_time {
            count = count.max_time(max_time);
        }
        let mut cursor = count.await.map_err(|error| error.to_string())?;
        let total = if cursor.advance().await.map_err(|error| error.to_string())? {
            let counted: Document = cursor
                .deserialize_current()
                .map_err(|error| error.to_string())?;
            match counted.get("n") {
                Some(Bson::Int32(n)) => *n as u64,
                Some(Bson::Int64(n)) => *n as u64,
                _ => 0,
            }
        } else {
            0
        };
        let mut paged = pipeline;
        if skip > 0 {
            paged.push(doc! { "$skip": skip as i64 });
        }
        if limit > 0 {
            paged.push(doc! { "$limit": limit });
        }
        let mut aggregate = handle.aggregate(paged).allow_disk_use(true);
        if let Some(max_time) = max_time {
            aggregate = aggregate.max_time(max_time);
        }
        let mut cursor = aggregate.await.map_err(|error| error.to_string())?;
        let mut documents = Vec::new();
        while cursor.advance().await.map_err(|error| error.to_string())? {
            documents.push(
                cursor
                    .deserialize_current()
                    .map_err(|error| error.to_string())?,
            );
        }
        Ok(Page {
            documents,
            total,
            elapsed: started.elapsed(),
        })
    })
}

/// What the storage engine keeps about a collection, as Compass shows it
/// over the document count. `$collStats` reads it without scanning a
/// document.
#[derive(Clone, Copy, Default)]
pub(crate) struct CollectionStats {
    pub count: u64,
    /// The documents' size, uncompressed.
    pub size: u64,
    pub avg_document_size: u64,
    /// What the documents take on disk, compressed.
    pub storage_size: u64,
    pub free_storage_size: u64,
    pub indexes: u64,
    pub index_size: u64,
}

pub(crate) fn collection_stats(
    client: &Client,
    database: &str,
    collection: &str,
) -> Result<CollectionStats, String> {
    use mongodb::bson::{Bson, Document, doc};
    let number = |document: &Document, key: &str| match document.get(key) {
        Some(Bson::Int32(n)) => *n as u64,
        Some(Bson::Int64(n)) => *n as u64,
        Some(Bson::Double(n)) => *n as u64,
        _ => 0,
    };
    let runtime = runtime()?;
    runtime.block_on(async {
        let mut cursor = client
            .database(database)
            .collection::<Document>(collection)
            .aggregate([doc! { "$collStats": { "storageStats": {} } }])
            .await
            .map_err(|error| error.to_string())?;
        // A sharded collection answers once per shard; they add up.
        let mut stats = CollectionStats::default();
        while cursor.advance().await.map_err(|error| error.to_string())? {
            let answer: Document = cursor
                .deserialize_current()
                .map_err(|error| error.to_string())?;
            let Ok(storage) = answer.get_document("storageStats") else {
                continue;
            };
            stats.count += number(storage, "count");
            stats.size += number(storage, "size");
            stats.storage_size += number(storage, "storageSize");
            stats.free_storage_size += number(storage, "freeStorageSize");
            stats.indexes = stats.indexes.max(number(storage, "nindexes"));
            stats.index_size += number(storage, "totalIndexSize");
        }
        stats.avg_document_size = stats.size.checked_div(stats.count).unwrap_or(0);
        Ok(stats)
    })
}

/// A collection's indexes, as `listIndexes` gives them: `name`, `key` and
/// options such as `unique` or `expireAfterSeconds`.
pub(crate) fn indexes(
    client: &Client,
    database: &str,
    collection: &str,
) -> Result<Vec<mongodb::bson::Document>, String> {
    let runtime = runtime()?;
    runtime.block_on(async {
        let mut cursor = client
            .database(database)
            .collection::<mongodb::bson::Document>(collection)
            .list_indexes()
            .await
            .map_err(|error| error.to_string())?;
        let mut out = Vec::new();
        while cursor.advance().await.map_err(|error| error.to_string())? {
            let model = cursor
                .deserialize_current()
                .map_err(|error| error.to_string())?;
            let mut spec = mongodb::bson::to_document(&model).map_err(|error| error.to_string())?;
            // The model spells options in full; the spec is what `createIndexes`
            // takes back: key, name and the options set.
            if let Ok(options) = spec.get_document("options").cloned() {
                spec.remove("options");
                spec.extend(options);
            }
            out.push(spec);
        }
        Ok(out)
    })
}

/// Creates an index from its spec: `{ key: {…}, name: '…', unique: true }`.
pub(crate) fn create_index(
    client: &Client,
    database: &str,
    collection: &str,
    spec: mongodb::bson::Document,
) -> Result<(), String> {
    let runtime = runtime()?;
    runtime.block_on(async {
        client
            .database(database)
            .run_command(mongodb::bson::doc! { "createIndexes": collection, "indexes": [spec] })
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    })
}

pub(crate) fn drop_index(
    client: &Client,
    database: &str,
    collection: &str,
    name: &str,
) -> Result<(), String> {
    let runtime = runtime()?;
    runtime.block_on(async {
        client
            .database(database)
            .run_command(mongodb::bson::doc! { "dropIndexes": collection, "index": name })
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    })
}

/// Edits an index the way Mongster does, since MongoDB cannot change one:
/// drops it and creates the edited one, putting the old one back if the
/// new one fails.
pub(crate) fn replace_index(
    client: &Client,
    database: &str,
    collection: &str,
    old: &mongodb::bson::Document,
    spec: mongodb::bson::Document,
) -> Result<(), String> {
    let name = old.get_str("name").map_err(|error| error.to_string())?;
    drop_index(client, database, collection, name)?;
    if let Err(error) = create_index(client, database, collection, spec) {
        let mut previous = old.clone();
        previous.remove("v");
        previous.remove("ns");
        let _ = create_index(client, database, collection, previous);
        return Err(error);
    }
    Ok(())
}

/// The functions a database keeps in `system.js`, by name, with their code.
pub(crate) fn functions(client: &Client, database: &str) -> Result<Vec<(String, String)>, String> {
    use mongodb::bson::{Bson, Document};
    let runtime = runtime()?;
    runtime.block_on(async {
        let mut cursor = client
            .database(database)
            .collection::<Document>("system.js")
            .find(Document::new())
            .sort(mongodb::bson::doc! { "_id": 1 })
            .await
            .map_err(|error| error.to_string())?;
        let mut out = Vec::new();
        while cursor.advance().await.map_err(|error| error.to_string())? {
            let document: Document = cursor
                .deserialize_current()
                .map_err(|error| error.to_string())?;
            let name = match document.get("_id") {
                Some(Bson::String(name)) => name.clone(),
                Some(other) => other.to_string(),
                None => continue,
            };
            let code = match document.get("value") {
                Some(Bson::JavaScriptCode(code)) => code.clone(),
                Some(Bson::JavaScriptCodeWithScope(code)) => code.code.clone(),
                Some(Bson::String(code)) => code.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            };
            out.push((name, code));
        }
        Ok(out)
    })
}

/// Saves a function in `system.js`, replacing `original` when it is
/// renamed.
pub(crate) fn save_function(
    client: &Client,
    database: &str,
    original: Option<&str>,
    name: &str,
    code: &str,
) -> Result<(), String> {
    use mongodb::bson::{Bson, Document, doc};
    let runtime = runtime()?;
    runtime.block_on(async {
        let functions = client
            .database(database)
            .collection::<Document>("system.js");
        functions
            .replace_one(
                doc! { "_id": name },
                doc! { "_id": name, "value": Bson::JavaScriptCode(code.to_owned()) },
            )
            .upsert(true)
            .await
            .map_err(|error| error.to_string())?;
        if let Some(original) = original.filter(|original| *original != name) {
            functions
                .delete_one(doc! { "_id": original })
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    })
}

pub(crate) fn remove_function(client: &Client, database: &str, name: &str) -> Result<(), String> {
    use mongodb::bson::{Document, doc};
    let runtime = runtime()?;
    runtime.block_on(async {
        client
            .database(database)
            .collection::<Document>("system.js")
            .delete_one(doc! { "_id": name })
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    })
}

/// A database's users, each with its roles as `role@db, …`.
pub(crate) fn users(client: &Client, database: &str) -> Result<Vec<(String, String)>, String> {
    use mongodb::bson::{Bson, doc};
    let runtime = runtime()?;
    runtime.block_on(async {
        let answer = client
            .database(database)
            .run_command(doc! { "usersInfo": 1 })
            .await
            .map_err(|error| error.to_string())?;
        let users = answer.get_array("users").cloned().unwrap_or_default();
        Ok(users
            .into_iter()
            .filter_map(|user| match user {
                Bson::Document(user) => Some(user),
                _ => None,
            })
            .map(|user| {
                let name = user.get_str("user").unwrap_or_default().to_owned();
                let roles = user
                    .get_array("roles")
                    .map(|roles| {
                        roles
                            .iter()
                            .filter_map(|role| match role {
                                Bson::Document(role) => Some(format!(
                                    "{}@{}",
                                    role.get_str("role").unwrap_or_default(),
                                    role.get_str("db").unwrap_or_default()
                                )),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                (name, roles)
            })
            .collect())
    })
}

#[cfg(test)]
mod describe_tests {
    use super::*;

    #[test]
    fn collections_sort_by_name_whatever_the_case() {
        let mut names: Vec<String> = [
            "dock_door",
            "Dispatch",
            "damaged",
            "daily",
            "dispatch",
            "Audit",
        ]
        .map(String::from)
        .to_vec();
        sort_names(&mut names);
        assert_eq!(
            names,
            [
                "Audit",
                "daily",
                "damaged",
                "Dispatch",
                "dispatch",
                "dock_door"
            ]
        );
    }

    #[test]
    fn imports_read_what_export_writes() {
        use mongodb::bson::{Bson, doc, oid::ObjectId};
        let id = ObjectId::new();
        let csv = format!(
            "_id,name,age,address.city,tags,note\n{},\"Ana, \"\"A\"\"\",42,Lima,\"[1,2]\",\n",
            id.to_hex()
        );
        let documents = super::csv_documents(&csv).unwrap();
        assert_eq!(
            documents,
            vec![doc! {
                "_id": id,
                "name": "Ana, \"A\"",
                "age": 42,
                "address": { "city": "Lima" },
                "tags": [1, 2],
            }]
        );
        let json = format!("[{{\"_id\":{{\"$oid\":\"{}\"}},\"n\":1}}]", id.to_hex());
        let documents = super::json_documents(&json).unwrap();
        assert_eq!(documents[0].get("_id"), Some(&Bson::ObjectId(id)));
        let lines = super::json_documents("{\"a\":1}\n\n{\"a\":2}\n").unwrap();
        assert_eq!(lines.len(), 2);
        assert!(super::json_documents("[1]").is_err());
    }

    #[test]
    fn connection_errors_read_as_one_sentence() {
        let refused = "Kind: Server selection timeout: No available servers. Topology: { Type: Unknown, Servers: [ { Address: localhost:27017, Type: Unknown, Error: Kind: I/O error: Connection refused (os error 111), labels: {} } ] }";
        assert_eq!(
            describe(refused, "localhost:27017", 10),
            "Cannot connect to localhost:27017: the connection was refused. Is MongoDB running there?"
        );
        assert_eq!(
            describe(
                "Kind: Server selection timeout: No available servers.",
                "db:1",
                10
            ),
            "No server answered at db:1 within 10 seconds."
        );
        assert!(
            describe("Kind: Authentication failed.", "h", 10).starts_with("Authentication failed")
        );
        assert_eq!(describe("something odd\nmore", "h", 10), "something odd");
        assert_eq!(first_line(&"x".repeat(500)).chars().count(), 241);
    }
}
