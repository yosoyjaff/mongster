//! Scripts in the Classic shell line support more than
//! one statement, variables, `if`, `print`, writes, other collections and
//! databases. The script runs in QuickJS on a background thread; its `db`
//! reaches the server through one host function, values crossing as
//! Extended JSON. What it prints is the output; its last value, when it is
//! a cursor, documents or a document, is shown in the result views.
use mongodb::Client;
use mongodb::bson::{Bson, Document, doc};
use rquickjs::{Context, Function, Runtime, Value};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The most documents one read hands to a script; more needs a limit.
const MAX_DOCUMENTS: usize = 100_000;
/// How many documents of a script cursor the views show.
pub(crate) const SHOWN: i64 = 50;
/// The most documents of a script's last value the views take.
pub(crate) const MAX_SHOWN: usize = 1_000;
/// The most a script may print; the rest is dropped with a note.
const MAX_OUTPUT: usize = 1_000_000;

/// What a script left: what it printed, the documents of its last value,
/// and the error that stopped it.
#[derive(Default)]
pub(crate) struct Outcome {
    pub output: String,
    pub documents: Option<Vec<Document>>,
    pub error: Option<String>,
    pub elapsed: Duration,
}

/// The reads the query parser runs; any other call (a write, a command)
/// runs as a script, as Robo 3T runs it.
const READS: [&str; 7] = [
    ".find(",
    ".findOne(",
    ".count(",
    ".countDocuments(",
    ".estimatedDocumentCount(",
    ".distinct(",
    ".aggregate(",
];

/// Whether the shell line is one query the views can page through (a
/// `db…` read with no statement after it), rather than a script.
pub(crate) fn is_single_query(text: &str) -> bool {
    let text = text.trim().trim_end_matches(';').trim_end();
    if !text.starts_with("db.") && !text.starts_with("db[") {
        return false;
    }
    if !READS.iter().any(|read| text.contains(read)) {
        return false;
    }
    // The views run on one collection of the tab's database; a line naming
    // none they can read (`db.getSiblingDB('x').c.find()`) runs as a script,
    // which goes where it says.
    if super::bson_view::shell_collection(text).is_none() {
        return false;
    }
    // A `;` outside strings and comments means another statement follows.
    let mut chars = text.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == '\\' {
                    chars.next();
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                '\'' | '"' | '`' => quote = Some(c),
                ';' => return false,
                '/' if chars.peek() == Some(&'/') => return false,
                _ => {}
            },
        }
    }
    true
}

/// Runs `script` against `database`; `cancel` stops it between steps of
/// the interpreter. Blocking: run it on a background thread.
pub(crate) fn run(
    client: Client,
    database: String,
    script: &str,
    cancel: Arc<AtomicBool>,
) -> Outcome {
    // On a thread of its own with a deep stack: the interpreter's stack
    // limit is set well under it, so runaway recursion or nesting is an
    // error, never an overflow that takes the app down.
    let script = script.to_owned();
    let started = Instant::now();
    let worker = std::thread::Builder::new()
        .name("mongster-script".into())
        .stack_size(THREAD_STACK)
        .spawn(move || run_here(client, database, &script, cancel));
    match worker.map(|handle| handle.join()) {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) => Outcome {
            error: Some("The script stopped the interpreter unexpectedly.".into()),
            elapsed: started.elapsed(),
            ..Outcome::default()
        },
        Err(error) => Outcome {
            error: Some(format!("The script could not start: {error}")),
            elapsed: started.elapsed(),
            ..Outcome::default()
        },
    }
}

/// The script thread's stack, and the part of it the interpreter may use.
const THREAD_STACK: usize = 64 * 1024 * 1024;
const SCRIPT_STACK: usize = 16 * 1024 * 1024;

fn run_here(client: Client, database: String, script: &str, cancel: Arc<AtomicBool>) -> Outcome {
    let started = Instant::now();
    let output = Rc::new(RefCell::new(String::new()));
    let mut outcome = match execute(client, database, script, cancel, output.clone()) {
        Ok(documents) => Outcome {
            documents,
            ..Outcome::default()
        },
        Err(error) => Outcome {
            error: Some(error),
            ..Outcome::default()
        },
    };
    outcome.output = output.take();
    outcome.elapsed = started.elapsed();
    outcome
}

fn execute(
    client: Client,
    database: String,
    script: &str,
    cancel: Arc<AtomicBool>,
    output: Rc<RefCell<String>>,
) -> Result<Option<Vec<Document>>, String> {
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(512 * 1024 * 1024);
    runtime.set_max_stack_size(SCRIPT_STACK);
    runtime.set_interrupt_handler(Some(Box::new(move || cancel.load(Ordering::Relaxed))));
    let context = Context::full(&runtime).map_err(|e| e.to_string())?;
    context.with(|ctx| -> Result<Option<Vec<Document>>, String> {
        let error = |e: rquickjs::Error| describe(&ctx, e);
        let globals = ctx.globals();
        let printed = output.clone();
        globals
            .set(
                "__mongsterPrint",
                Function::new(ctx.clone(), move |line: String| {
                    let mut out = printed.borrow_mut();
                    if out.len() >= MAX_OUTPUT {
                        return;
                    }
                    if out.len() + line.len() + 1 > MAX_OUTPUT {
                        let mut end = MAX_OUTPUT.saturating_sub(out.len());
                        while !line.is_char_boundary(end) {
                            end -= 1;
                        }
                        out.push_str(&line[..end]);
                        out.push_str("\n… the output was cut at 1 MB.\n");
                        return;
                    }
                    out.push_str(&line);
                    out.push('\n');
                })
                .map_err(error)?,
            )
            .map_err(error)?;
        let (bridge_client, bridge_db) = (client.clone(), database.clone());
        globals
            .set(
                "__mongsterCall",
                Function::new(ctx.clone(), move |request: String| -> String {
                    let answer = match call(&bridge_client, &bridge_db, &request) {
                        Ok(value) => serde_json::json!({ "ok": value }),
                        Err(message) => serde_json::json!({ "error": message }),
                    };
                    answer.to_string()
                })
                .map_err(error)?,
            )
            .map_err(error)?;
        globals
            .set("__mongsterShown", SHOWN as f64)
            .map_err(error)?;
        globals
            .set("__mongsterDb", database.clone())
            .map_err(error)?;
        ctx.eval::<(), _>(SHIM).map_err(error)?;
        let last: Value = ctx.eval(script).map_err(error)?;
        // The last value, as Extended JSON documents, when it has any.
        let shown: Function = globals.get("__mongsterShow").map_err(error)?;
        let json: Option<String> = shown.call((last,)).map_err(error)?;
        let Some(json) = json else {
            return Ok(None);
        };
        let value: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        let Bson::Array(mut items) = Bson::try_from(value).map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        if items.len() > MAX_SHOWN {
            let note = format!(
                "Showing the first {MAX_SHOWN} of {} documents.\n",
                items.len()
            );
            output.borrow_mut().push_str(&note);
            items.truncate(MAX_SHOWN);
        }
        Ok(Some(
            items
                .into_iter()
                .map(|item| match item {
                    Bson::Document(document) => document,
                    other => doc! { "value": other },
                })
                .collect(),
        ))
    })
}

/// A script error as one readable line, with where it happened.
fn describe(ctx: &rquickjs::Ctx<'_>, error: rquickjs::Error) -> String {
    if !matches!(error, rquickjs::Error::Exception) {
        return error.to_string();
    }
    let caught = ctx.catch();
    if let Some(exception) = caught.as_exception() {
        let message = exception.message().unwrap_or_default();
        let line = exception
            .stack()
            .and_then(|stack| {
                stack
                    .lines()
                    .find_map(|line| line.trim().strip_prefix("at "))
                    .map(str::to_owned)
            })
            .map(|at| format!(" ({at})"))
            .unwrap_or_default();
        return format!("{message}{line}");
    }
    if caught.is_null() || caught.is_undefined() {
        return "The script was stopped.".into();
    }
    caught
        .as_string()
        .and_then(|text| text.to_string().ok())
        .unwrap_or_else(|| "The script threw a value that is not an error.".into())
}

/// A count as the shell gives it: a plain number while it fits one.
fn count(n: u64) -> Bson {
    i32::try_from(n).map_or(Bson::Int64(n as i64), Bson::Int32)
}

/// A number from Extended JSON, whatever its width.
fn number(value: Option<&Bson>) -> Option<i64> {
    match value? {
        Bson::Int32(n) => Some(i64::from(*n)),
        Bson::Int64(n) => Some(*n),
        Bson::Double(n) => Some(*n as i64),
        _ => None,
    }
}

/// One request of the script's `db`, as Extended JSON in and out.
fn call(client: &Client, default_db: &str, request: &str) -> Result<serde_json::Value, String> {
    let value: serde_json::Value = serde_json::from_str(request).map_err(|e| e.to_string())?;
    let Bson::Document(request) = Bson::try_from(value).map_err(|e| e.to_string())? else {
        return Err("A request must be a document.".into());
    };
    let op = request.get_str("op").unwrap_or_default().to_owned();
    let database = client.database(request.get_str("db").unwrap_or(default_db));
    let collection = database.collection::<Document>(request.get_str("coll").unwrap_or_default());
    let document = |key: &str| request.get_document(key).cloned().unwrap_or_default();
    let optional = |key: &str| request.get_document(key).ok().cloned();
    let documents = |key: &str| -> Vec<Document> {
        request
            .get_array(key)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_document().cloned())
                    .collect()
            })
            .unwrap_or_default()
    };
    let collect =
        |items: Vec<Document>| Bson::Array(items.into_iter().map(Bson::Document).collect());
    let too_many = || format!("More than {MAX_DOCUMENTS} documents: add a limit.");
    let written = |pairs: Document| Bson::Document(pairs);
    let answer: Bson = super::mongo::runtime()?.block_on(async {
        let failed = |e: mongodb::error::Error| e.to_string();
        Ok::<Bson, String>(match op.as_str() {
            "find" => {
                let mut find = collection.find(document("filter"));
                if let Some(projection) = optional("projection") {
                    find = find.projection(projection);
                }
                if let Some(sort) = optional("sort") {
                    find = find.sort(sort);
                }
                if let Some(skip) = number(request.get("skip")).filter(|n| *n > 0) {
                    find = find.skip(skip as u64);
                }
                if let Some(limit) = number(request.get("limit")).filter(|n| *n != 0) {
                    find = find.limit(limit);
                }
                let mut cursor = find.await.map_err(failed)?;
                let mut items = Vec::new();
                while cursor.advance().await.map_err(failed)? {
                    if items.len() == MAX_DOCUMENTS {
                        return Err(too_many());
                    }
                    items.push(cursor.deserialize_current().map_err(failed)?);
                }
                collect(items)
            }
            "findOne" => {
                let mut find = collection.find_one(document("filter"));
                if let Some(projection) = optional("projection") {
                    find = find.projection(projection);
                }
                find.await
                    .map_err(failed)?
                    .map_or(Bson::Null, Bson::Document)
            }
            "count" => count(
                collection
                    .count_documents(document("filter"))
                    .await
                    .map_err(failed)?,
            ),
            "estimatedCount" => count(
                collection
                    .estimated_document_count()
                    .await
                    .map_err(failed)?,
            ),
            "distinct" => Bson::Array(
                collection
                    .distinct(
                        request.get_str("field").unwrap_or_default(),
                        document("filter"),
                    )
                    .await
                    .map_err(failed)?,
            ),
            "aggregate" => {
                let mut cursor = collection
                    .aggregate(documents("pipeline"))
                    .allow_disk_use(true)
                    .await
                    .map_err(failed)?;
                let mut items = Vec::new();
                while cursor.advance().await.map_err(failed)? {
                    if items.len() == MAX_DOCUMENTS {
                        return Err(too_many());
                    }
                    items.push(cursor.deserialize_current().map_err(failed)?);
                }
                collect(items)
            }
            "insertOne" => {
                let result = collection
                    .insert_one(document("document"))
                    .await
                    .map_err(failed)?;
                written(doc! { "acknowledged": true, "insertedId": result.inserted_id })
            }
            "insertMany" => {
                let result = collection
                    .insert_many(documents("documents"))
                    .await
                    .map_err(failed)?;
                let mut ids: Vec<(usize, Bson)> = result.inserted_ids.into_iter().collect();
                ids.sort_by_key(|(index, _)| *index);
                let ids: Vec<Bson> = ids.into_iter().map(|(_, id)| id).collect();
                written(doc! { "acknowledged": true, "insertedIds": ids })
            }
            "updateOne" | "updateMany" | "replaceOne" => {
                let upsert = request.get_bool("upsert").unwrap_or(false);
                let options = mongodb::options::UpdateOptions::builder()
                    .upsert(upsert)
                    .build();
                let filter = document("filter");
                let result = if op == "replaceOne" {
                    collection
                        .replace_one(filter, document("replacement"))
                        .with_options(
                            mongodb::options::ReplaceOptions::builder()
                                .upsert(upsert)
                                .build(),
                        )
                        .await
                        .map_err(failed)?
                } else {
                    let update: mongodb::options::UpdateModifications = match request.get("update")
                    {
                        Some(Bson::Array(_)) => documents("update").into(),
                        _ => document("update").into(),
                    };
                    if op == "updateOne" {
                        collection
                            .update_one(filter, update)
                            .with_options(options)
                            .await
                            .map_err(failed)?
                    } else {
                        collection
                            .update_many(filter, update)
                            .with_options(options)
                            .await
                            .map_err(failed)?
                    }
                };
                written(doc! {
                    "acknowledged": true,
                    "matchedCount": count(result.matched_count),
                    "modifiedCount": count(result.modified_count),
                    "upsertedId": result.upserted_id.unwrap_or(Bson::Null),
                })
            }
            "deleteOne" | "deleteMany" => {
                let filter = document("filter");
                let result = if op == "deleteOne" {
                    collection.delete_one(filter).await
                } else {
                    collection.delete_many(filter).await
                }
                .map_err(failed)?;
                written(doc! { "acknowledged": true, "deletedCount": count(result.deleted_count) })
            }
            "runCommand" => Bson::Document(
                database
                    .run_command(document("command"))
                    .await
                    .map_err(failed)?,
            ),
            "collectionNames" => Bson::Array(
                database
                    .list_collection_names()
                    .await
                    .map_err(failed)?
                    .into_iter()
                    .map(Bson::String)
                    .collect(),
            ),
            other => return Err(format!("{other} is not something a script can ask for.")),
        })
    })?;
    Ok(answer.into_canonical_extjson())
}

/// The script's world: `db`, collections, cursors, the shell's helpers and
/// types, and how values cross to the host as Extended JSON.
const SHIM: &str = r#"
(function (g) {
  function ObjectId(hex) {
    if (!(this instanceof ObjectId)) return new ObjectId(hex);
    if (hex === undefined) {
      var t = Math.floor(Date.now() / 1000).toString(16);
      hex = ("00000000" + t).slice(-8);
      while (hex.length < 24) hex += Math.floor(Math.random() * 16).toString(16);
    }
    hex = String(hex);
    if (!/^[0-9a-fA-F]{24}$/.test(hex)) throw new Error("ObjectId takes 24 hex characters: " + hex);
    this.str = hex.toLowerCase();
  }
  ObjectId.prototype.toString = function () { return 'ObjectId("' + this.str + '")'; };
  ObjectId.prototype.valueOf = function () { return this.str; };
  ObjectId.prototype.equals = function (o) { return o instanceof ObjectId && o.str === this.str; };
  ObjectId.prototype.getTimestamp = function () { return new Date(parseInt(this.str.slice(0, 8), 16) * 1000); };
  function NumberLong(v) {
    if (!(this instanceof NumberLong)) return new NumberLong(v);
    this.value = String(v === undefined ? 0 : v);
  }
  NumberLong.prototype.valueOf = function () { return Number(this.value); };
  NumberLong.prototype.toNumber = NumberLong.prototype.valueOf;
  NumberLong.prototype.toString = function () { return 'NumberLong("' + this.value + '")'; };
  function NumberDecimal(v) {
    if (!(this instanceof NumberDecimal)) return new NumberDecimal(v);
    this.value = String(v === undefined ? 0 : v);
  }
  NumberDecimal.prototype.valueOf = function () { return Number(this.value); };
  NumberDecimal.prototype.toString = function () { return 'NumberDecimal("' + this.value + '")'; };
  function NumberInt(v) { return Math.trunc(Number(v || 0)) | 0; }
  function ISODate(s) {
    var d = s === undefined ? new Date() : new Date(s);
    if (isNaN(d.getTime())) throw new Error("ISODate cannot read " + s);
    return d;
  }

  // Values to the host, as Extended JSON.
  function toEJ(v, seen) {
    if (v === null || v === undefined) return null;
    if (typeof v === "bigint") return { $numberLong: String(v) };
    if (typeof v === "object") {
      seen = seen || [];
      if (seen.indexOf(v) !== -1) throw new Error("A value refers to itself and cannot be sent to the server.");
      seen = seen.concat([v]);
    }
    if (v instanceof ObjectId) return { $oid: v.str };
    if (v instanceof Date) return { $date: { $numberLong: String(v.getTime()) } };
    if (v instanceof NumberLong) return { $numberLong: v.value };
    if (v instanceof NumberDecimal) return { $numberDecimal: v.value };
    if (v instanceof RegExp) return { $regularExpression: { pattern: v.source, options: v.flags.replace(/[gyu]/g, "") } };
    if (Array.isArray(v)) return v.map(function (x) { return toEJ(x, seen); });
    if (typeof v === "number") {
      // Use int32 where it fits and double otherwise.
      if (Number.isInteger(v) && v >= -2147483648 && v <= 2147483647 && !Object.is(v, -0)) return v;
      return { $numberDouble: String(v) };
    }
    if (typeof v === "object") {
      var out = {};
      for (var k in v) if (Object.prototype.hasOwnProperty.call(v, k) && typeof v[k] !== "function") out[k] = toEJ(v[k], seen);
      return out;
    }
    return v;
  }
  // Values from the host, with the shell's types back.
  function fromEJ(v) {
    if (v === null || typeof v !== "object") return v;
    if (Array.isArray(v)) return v.map(fromEJ);
    var keys = Object.keys(v);
    if (keys.length === 1) {
      var k = keys[0], x = v[k];
      if (k === "$oid") return new ObjectId(x);
      if (k === "$date") return new Date(typeof x === "object" ? Number(x.$numberLong) : x);
      if (k === "$numberInt" || k === "$numberDouble") return Number(x);
      if (k === "$numberLong") return new NumberLong(x);
      if (k === "$numberDecimal") return new NumberDecimal(x);
      if (k === "$regularExpression") return new RegExp(x.pattern, x.options.replace(/[^imsu]/g, ""));
    }
    var out = {};
    for (var i = 0; i < keys.length; i++) out[keys[i]] = fromEJ(v[keys[i]]);
    return out;
  }
  function call(request) {
    var answer = JSON.parse(g.__mongsterCall(JSON.stringify(toEJ(request))));
    if (answer.error !== undefined) throw new Error(answer.error);
    return fromEJ(answer.ok);
  }

  // The shell's printing.
  function tojson(v, indent, inline, seen) {
    indent = indent || "";
    var next = indent + "\t";
    if (v === null) return "null";
    if (typeof v === "bigint") return 'NumberLong("' + String(v) + '")';
    if (typeof v === "object") {
      seen = seen || [];
      if (seen.indexOf(v) !== -1) return "[Circular]";
      seen = seen.concat([v]);
      if (typeof Promise !== "undefined" && v instanceof Promise) return "Promise { … }";
    }
    if (v === undefined) return "undefined";
    if (v instanceof ObjectId || v instanceof NumberLong || v instanceof NumberDecimal) return v.toString();
    if (v instanceof Date) return isNaN(v.getTime()) ? "Invalid Date" : 'ISODate("' + v.toISOString() + '")';
    if (v instanceof RegExp) return String(v);
    if (typeof v === "string") return JSON.stringify(v);
    if (typeof v !== "object") return String(v);
    if (v.__mongsterCursor) v = v.toArray();
    if (Array.isArray(v)) {
      if (v.length === 0) return "[ ]";
      var items = v.map(function (x) { return tojson(x, next, inline, seen); });
      return inline ? "[ " + items.join(", ") + " ]" : "[\n" + next + items.join(",\n" + next) + "\n" + indent + "]";
    }
    var keys = Object.keys(v).filter(function (k) { return typeof v[k] !== "function"; });
    if (keys.length === 0) return "{ }";
    var parts = keys.map(function (k) { return JSON.stringify(k) + " : " + tojson(v[k], next, inline, seen); });
    return inline ? "{ " + parts.join(", ") + " }" : "{\n" + next + parts.join(",\n" + next) + "\n" + indent + "}";
  }
  function print() {
    var parts = [];
    for (var i = 0; i < arguments.length; i++) {
      var a = arguments[i];
      parts.push(typeof a === "string" ? a : tojson(a, "", true));
    }
    g.__mongsterPrint(parts.join(" "));
  }
  function printjson(v) { g.__mongsterPrint(tojson(v)); }

  // A find: built lazily, read once something asks for its documents.
  function Cursor(db, coll, filter, projection) {
    this.__mongsterCursor = true;
    this._req = { op: "find", db: db, coll: coll, filter: filter || {}, projection: projection || undefined };
    this._docs = null;
    this._at = 0;
  }
  Cursor.prototype.sort = function (s) { this._req.sort = s; return this; };
  Cursor.prototype.limit = function (n) { this._req.limit = n; return this; };
  Cursor.prototype.skip = function (n) { this._req.skip = n; return this; };
  Cursor.prototype.projection = function (p) { this._req.projection = p; return this; };
  ["batchSize", "pretty", "maxTimeMS", "hint", "collation", "comment", "noCursorTimeout", "allowDiskUse"].forEach(function (m) {
    Cursor.prototype[m] = function () { return this; };
  });
  Cursor.prototype.toArray = function () {
    if (this._docs === null) this._docs = this._req.op === "find" ? call(this._req) : this._docs;
    return this._docs.slice();
  };
  Cursor.prototype.hasNext = function () { this.toArray(); return this._at < this._docs.length; };
  Cursor.prototype.next = function () {
    if (!this.hasNext()) throw new Error("The cursor has no more documents.");
    return this._docs[this._at++];
  };
  Cursor.prototype.tryNext = function () { return this.hasNext() ? this.next() : null; };
  Cursor.prototype.forEach = function (f) { while (this.hasNext()) f(this.next()); };
  Cursor.prototype.map = function (f) { var out = []; while (this.hasNext()) out.push(f(this.next())); return out; };
  Cursor.prototype.itcount = function () { var n = 0; while (this.hasNext()) { this.next(); n++; } return n; };
  Cursor.prototype.count = function () { return call({ op: "count", db: this._req.db, coll: this._req.coll, filter: this._req.filter }).valueOf(); };
  Cursor.prototype.size = function () { return this.toArray().length; };
  Cursor.prototype.toString = function () { return tojson(this.toArray()); };
  function ArrayCursor(docs) { this.__mongsterCursor = true; this._req = { op: "array" }; this._docs = docs; this._at = 0; }
  ArrayCursor.prototype = Object.create(Cursor.prototype);

  function Collection(db, name) { this._db = db; this._name = name; }
  var C = Collection.prototype;
  C.getName = function () { return this._name; };
  C.getFullName = function () { return this._db + "." + this._name; };
  C._ask = function (op, args) {
    var request = { op: op, db: this._db, coll: this._name };
    for (var k in args) request[k] = args[k];
    return call(request);
  };
  C.find = function (filter, projection) { return new Cursor(this._db, this._name, filter, projection); };
  C.findOne = function (filter, projection) { return this._ask("findOne", { filter: filter || {}, projection: projection }); };
  C.countDocuments = function (filter) { return this._ask("count", { filter: filter || {} }).valueOf(); };
  C.count = C.countDocuments;
  C.estimatedDocumentCount = function () { return this._ask("estimatedCount", {}).valueOf(); };
  C.distinct = function (field, filter) { return this._ask("distinct", { field: field, filter: filter || {} }); };
  C.aggregate = function (pipeline) {
    if (!Array.isArray(pipeline)) pipeline = Array.prototype.slice.call(arguments);
    return new ArrayCursor(this._ask("aggregate", { pipeline: pipeline }));
  };
  C.insertOne = function (doc) { return this._ask("insertOne", { document: doc }); };
  C.insertMany = function (docs) { return this._ask("insertMany", { documents: docs }); };
  C.insert = function (d) { return Array.isArray(d) ? this.insertMany(d) : this.insertOne(d); };
  C.updateOne = function (f, u, o) { return this._ask("updateOne", { filter: f, update: u, upsert: !!(o && o.upsert) }); };
  C.updateMany = function (f, u, o) { return this._ask("updateMany", { filter: f, update: u, upsert: !!(o && o.upsert) }); };
  C.replaceOne = function (f, r, o) { return this._ask("replaceOne", { filter: f, replacement: r, upsert: !!(o && o.upsert) }); };
  C.deleteOne = function (f) { return this._ask("deleteOne", { filter: f }); };
  C.deleteMany = function (f) { return this._ask("deleteMany", { filter: f }); };
  C.remove = function (f) { return this.deleteMany(f); };

  function Database(name) { this._name = name; }
  Database.prototype.getName = function () { return this._name; };
  function named(what, name) {
    if (typeof name !== "string" || name.length === 0) throw new Error(what + " takes a name: a non-empty string.");
    return name;
  }
  Database.prototype.getCollection = function (name) { return new Collection(this._name, named("getCollection", name)); };
  Database.prototype.getSiblingDB = function (name) { return database(named("getSiblingDB", name)); };
  Database.prototype.runCommand = function (command) {
    if (typeof command === "string") { var c = {}; c[command] = 1; command = c; }
    return call({ op: "runCommand", db: this._name, command: command });
  };
  Database.prototype.adminCommand = function (command) { return this.getSiblingDB("admin").runCommand(command); };
  Database.prototype.getCollectionNames = function () { return call({ op: "collectionNames", db: this._name }); };
  Database.prototype.toString = function () { return this._name; };
  // `db.products` is `db.getCollection('products')`, as in the shell.
  function database(name) {
    return new Proxy(new Database(name), {
      get: function (target, key) {
        if (typeof key !== "string" || key in target) return target[key];
        return target.getCollection(key);
      }
    });
  }

  // The views take a cursor's first documents, documents, or a document.
  g.__mongsterShow = function (v) {
    if (v === undefined || v === null) return null;
    if (v instanceof Collection) { print(v.getFullName()); return null; }
    if (v instanceof Database) { print(v.getName()); return null; }
    if (v && v.__mongsterCursor) {
      if (v._req.op === "find" && v._docs === null && !v._req.limit) {
        v._req.limit = g.__mongsterShown;
      }
      return JSON.stringify(toEJ(v.toArray()));
    }
    if (Array.isArray(v)) {
      if (v.length === 0 || !v.every(function (x) { return x !== null && typeof x === "object" && !Array.isArray(x); })) {
        print(tojson(v));
        return null;
      }
      return JSON.stringify(toEJ(v));
    }
    var plain = typeof v === "object" && !(v instanceof Date) && !(v instanceof ObjectId) &&
      !(v instanceof RegExp) && !(v instanceof NumberLong) && !(v instanceof NumberDecimal) &&
      !(typeof Promise !== "undefined" && v instanceof Promise);
    if (plain) {
      return JSON.stringify(toEJ([v]));
    }
    print(tojson(v));
    return null;
  };

  g.db = database(g.__mongsterDb);
  g.ObjectId = ObjectId;
  g.NumberLong = NumberLong;
  g.NumberDecimal = NumberDecimal;
  g.NumberInt = NumberInt;
  g.ISODate = ISODate;
  g.print = print;
  g.printjson = printjson;
  g.tojson = tojson;
})(globalThis);
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_queries_and_scripts_are_told_apart() {
        assert!(is_single_query("db.getCollection('a').find({})"));
        assert!(is_single_query("db.getCollection('a').find({ a: ';' });"));
        assert!(is_single_query(
            "db.getCollection('a')\n  .find({})\n  .sort({ a: 1 })"
        ));
        assert!(!is_single_query("var x = 1; db.a.find({})"));
        assert!(!is_single_query("db.a.find({}); print(1)"));
        assert!(!is_single_query("print('x')"));
        assert!(!is_single_query("db.a.find({}) // note"));
        // A one-line write runs as a script.
        assert!(!is_single_query(
            "db.getCollection('orders').deleteOne({_id: ObjectId(\"6ac6d196bbabcc964344bb29\")})"
        ));
        assert!(!is_single_query(
            "db.a.findOneAndUpdate({}, { $set: { a: 1 } })"
        ));
        assert!(is_single_query("db.a.countDocuments({})"));
    }

    /// Every method the script bridge offers, typed alone on one line the way
    /// Robo 3T users type it, reaches something that runs it: the query
    /// parser when it is a read it reads, the script runner otherwise. A
    /// method added to the bridge is covered without touching this test.
    #[test]
    fn every_bridge_method_runs_from_one_line() {
        fn methods<'a>(prefix: &'a str) -> impl Iterator<Item = &'a str> + 'a {
            SHIM.lines().filter_map(move |line| {
                let name = line.trim().strip_prefix(prefix)?.split(' ').next()?;
                (!name.starts_with('_') && line.contains(" = ")).then_some(name)
            })
        }
        let arguments = |name: &str| match name {
            "distinct" => "'a', {}",
            "aggregate" => "[{ $match: {} }]",
            "insertMany" | "insert" => "[{ a: 1 }]",
            "updateOne" | "updateMany" => "{}, { $set: { a: 1 } }",
            "replaceOne" => "{}, { a: 1 }",
            "getCollection" | "getSiblingDB" => "'a'",
            _ => "{}",
        };
        let lines: Vec<String> = methods("C.")
            .map(|m| format!("db.getCollection('t').{m}({})", arguments(m)))
            .chain(methods("Database.prototype.").map(|m| format!("db.{m}({})", arguments(m))))
            .collect();
        assert!(lines.len() > 15, "the bridge's methods were not found");
        for line in &lines {
            if is_single_query(line)
                && let Err(error) = crate::app::bson_view::parse_shell_query(line)
            {
                panic!("{line} goes to the query parser, which fails: {error}");
            }
        }
    }

    /// Against a real server, when `MONGSTER_TEST_URI` names one; in a
    /// database of its own that it drops afterwards.
    #[test]
    fn scripts_run_against_a_server() {
        let Ok(uri) = std::env::var("MONGSTER_TEST_URI") else {
            return;
        };
        let (client, _) = match super::super::mongo::connect(&uri, None) {
            Ok(connected) => connected,
            Err(error) => panic!("cannot connect to {uri}: {}", error.detail),
        };
        let db = "mongster_script_test".to_owned();
        let run = |script: &str| super::run(client.clone(), db.clone(), script, Arc::default());
        let setup = run(r#"
            db.carts.deleteMany({}); db.status.deleteMany({}); db.events.deleteMany({});
            db.carts.insertOne({ cartNumber: 10059387, payment: { token: "tok-1" } });
            db.status.insertOne({ token: "tok-1", shoppingCartStatus: "paid" });
            db.events.insertMany([
              { reference: "tok-1", routingKey: "payment.v1.new-payment", processed: true },
              { reference: "tok-1", routingKey: "payment.v1.new-payment", processed: true },
            ]);
        "#);
        assert_eq!(setup.error, None);
        // The user's script, on these collections.
        let outcome = run(r#"
            var cartNumber = 10059387;
            var cart = db.getCollection('carts').findOne({ cartNumber: cartNumber }, { 'payment.token': 1 });
            if (!cart || !cart.payment || !cart.payment.token) {
                print('El carro ' + cartNumber + ' no existe o no tiene token de pago');
            } else {
                var token = cart.payment.token;
                var ps = db.getCollection('status').updateOne(
                    { token: token }, { $set: { shoppingCartStatus: 'pending' } });
                var ev = db.getCollection('events').updateMany(
                    { reference: token, routingKey: 'payment.v1.new-payment' },
                    { $set: { processed: false } });
                if (ps.matchedCount === 0) {
                    print('No se encontró payment_status para el token ' + token);
                } else if (ev.matchedCount === 0) {
                    print('payment_status quedó en pending, pero no se encontró event_log');
                } else {
                    print('La orden del carro ' + cartNumber + ' fue enviada a procesar');
                }
            }
        "#);
        assert_eq!(outcome.error, None);
        assert_eq!(
            outcome.output,
            "La orden del carro 10059387 fue enviada a procesar\n"
        );
        let check = run(r#"
            print(db.status.findOne().shoppingCartStatus, db.events.countDocuments({ processed: false }));
            db.events.find({}, { _id: 0 }).sort({ reference: 1 })
        "#);
        assert_eq!(check.error, None);
        assert_eq!(check.output, "pending 2\n");
        assert_eq!(check.documents.as_ref().map(Vec::len), Some(2));
        // Types cross both ways.
        let types = run(r#"
            var id = ObjectId();
            db.carts.insertOne({ _id: id, at: ISODate("2024-01-02T03:04:05Z"), n: NumberLong(5), d: NumberDecimal("1.10") });
            var back = db.carts.findOne({ _id: id });
            print(back._id.equals(id), back.at instanceof Date, back.at.toISOString(), back.n + 1, String(back.d.value));
            printjson({ a: [1, "x", null], b: back._id.str.length });
        "#);
        assert_eq!(types.error, None, "{}", types.output);
        assert!(
            types
                .output
                .starts_with("true true 2024-01-02T03:04:05.000Z 6 1.10\n"),
            "{}",
            types.output
        );
        // A cursor without a limit shows its first batch.
        let many = run(
            "for (var i = 0; i < 120; i++) db.events.insertOne({ i: i }); db.events.find({ i: { $exists: true } })",
        );
        assert_eq!(many.documents.as_ref().map(Vec::len), Some(SHOWN as usize));
        // Errors say what and where; a stopped script says so.
        let syntax = run("var x = ;").error.unwrap();
        assert!(
            syntax.contains("SyntaxError") || syntax.contains("unexpected"),
            "{syntax}"
        );
        let missing = run("print(nope)").error.unwrap();
        assert!(missing.contains("nope"), "{missing}");
        let server = run("db.carts.insertOne({ _id: 1 }); db.carts.insertOne({ _id: 1 })")
            .error
            .unwrap();
        assert!(
            server.contains("E11000") || server.contains("duplicate"),
            "{server}"
        );
        let stop = Arc::new(AtomicBool::new(true));
        let stopped = super::run(client.clone(), db.clone(), "while (true) {}", stop);
        assert!(stopped.error.is_some());
        let _ = run("db.runCommand({ dropDatabase: 1 })");
    }

    // --- Trying to break it, without a server --------------------------------

    /// A client whose server is never there: any call fails fast.
    fn offline() -> Client {
        super::super::mongo::runtime().unwrap().block_on(async {
            let options = mongodb::options::ClientOptions::parse(
                "mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=300&connectTimeoutMS=300",
            )
            .await
            .unwrap();
            Client::with_options(options).unwrap()
        })
    }

    fn quick(script: &str) -> Outcome {
        run(offline(), "test".into(), script, Arc::default())
    }

    #[test]
    fn empty_and_comment_only_scripts_do_nothing() {
        for script in [
            "",
            "   \n\t ",
            "// nothing",
            "/* nothing */",
            ";",
            ";;;",
            "\u{feff}",
        ] {
            let outcome = quick(script);
            assert_eq!(outcome.error, None, "{script:?}");
            assert!(
                outcome.documents.is_none() && outcome.output.is_empty(),
                "{script:?}"
            );
        }
    }

    #[test]
    fn every_kind_of_error_is_an_error_not_a_crash() {
        for script in [
            "var x = ;",
            "if (",
            "}",
            "'unterminated",
            "`unterminated",
            "/* open",
            "var var = 1;",
            "return 5",
            "await 1",
            "nope()",
            "nope.nope",
            "null.x",
            "undefined()",
            "new 5",
            "throw 5",
            "throw null",
            "throw undefined",
            "throw { a: 1 }",
            "throw 'text'",
            "throw new TypeError('t')",
            "ObjectId('zz')",
            "ISODate('not a date')",
            "db.products.nope()",
            "db.getCollection()",
            "JSON.parse('{')",
            "decodeURIComponent('%')",
        ] {
            let outcome = quick(script);
            let error = outcome
                .error
                .unwrap_or_else(|| panic!("{script:?} gave no error"));
            assert!(!error.trim().is_empty(), "{script:?}");
        }
    }

    #[test]
    fn runaway_scripts_are_stopped() {
        // Recursion, strings and arrays that grow without end.
        assert!(quick("function f() { return f(); } f()").error.is_some());
        assert!(quick("var s = 'x'; while (true) s += s;").error.is_some());
        let deep = format!("{}1{}", "[".repeat(200_000), "]".repeat(200_000));
        assert!(quick(&deep).error.is_some(), "nesting beyond the parser");
        let deep = format!("{}1{}", "(".repeat(200_000), ")".repeat(200_000));
        assert!(quick(&deep).error.is_some());
        // Stop, from another thread, while it spins.
        let cancel = Arc::new(AtomicBool::new(false));
        let stopper = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            stopper.store(true, Ordering::Relaxed);
        });
        let started = Instant::now();
        let outcome = run(offline(), "test".into(), "while (true) {}", cancel);
        assert!(outcome.error.is_some());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn memory_has_a_ceiling() {
        let outcome = quick("var a = []; while (true) a.push(new Array(1000000).fill(1.5));");
        assert!(outcome.error.is_some());
    }

    #[test]
    fn output_stays_small_however_much_is_printed() {
        let outcome = quick("for (var i = 0; i < 300000; i++) print('line number ' + i);");
        assert_eq!(outcome.error, None);
        assert!(
            outcome.output.len() <= MAX_OUTPUT + 64,
            "{}",
            outcome.output.len()
        );
        assert!(outcome.output.ends_with("… the output was cut at 1 MB.\n"));
        let outcome = quick("print('x'.repeat(5000000))");
        assert!(outcome.output.len() <= MAX_OUTPUT + 64);
        let outcome = quick("print('é🚀'.repeat(400000))");
        assert!(outcome.output.is_char_boundary(outcome.output.len()));
    }

    #[test]
    fn printing_handles_every_value() {
        let outcome = quick(
            r#"
            var a = { name: "a" }; a.self = a;
            print(a);
            print(10n, [1, [2, [3]]], null, undefined, true, 1.5, NaN, Infinity);
            print(ObjectId("0123456789abcdef01234567"), ISODate("2024-01-01T00:00:00Z"));
            print(NumberLong(5), NumberDecimal("1.10"), /re/i, new Date(NaN));
            print("é 🚀 \u0000 \u202Ertl", function f() {}, Symbol("s"));
            printjson({ nested: { deep: [ { x: 1 } ] }, empty: {}, list: [] });
            print(Promise.resolve(1));
        "#,
        );
        assert_eq!(outcome.error, None, "{}", outcome.output);
        let out = &outcome.output;
        assert!(out.contains("[Circular]"), "{out}");
        assert!(out.contains("NumberLong(\"10\")"), "{out}");
        assert!(
            out.contains("ObjectId(\"0123456789abcdef01234567\")"),
            "{out}"
        );
        assert!(
            out.contains("ISODate(\"2024-01-01T00:00:00.000Z\")"),
            "{out}"
        );
        assert!(out.contains("Invalid Date"), "{out}");
        assert!(out.contains("Promise"), "{out}");
    }

    #[test]
    fn the_last_value_of_every_kind() {
        let documents = |script: &str| quick(script).documents.map(|d| d.len());
        assert_eq!(documents("42"), None);
        assert_eq!(quick("42").output, "42\n");
        assert_eq!(quick("'text'").output, "\"text\"\n");
        assert_eq!(documents("undefined"), None);
        assert_eq!(documents("null"), None);
        assert_eq!(documents("[1, 2, 3]"), None);
        assert_eq!(documents("[]"), None);
        assert_eq!(documents("[{ a: 1 }, 2]"), None);
        assert_eq!(documents("[{ a: 1 }, { b: 2 }]"), Some(2));
        assert_eq!(
            documents("({ a: 1, when: new Date(), id: ObjectId() })"),
            Some(1)
        );
        assert_eq!(documents("(function () {})"), None);
        assert_eq!(documents("Promise.resolve(5)"), None);
        assert_eq!(documents("new Date()"), None);
        assert_eq!(documents("ObjectId()"), None);
        assert_eq!(documents("10n"), None);
        assert_eq!(
            documents("({ big: 10n, nested: { list: [1, { x: 2 }] } })"),
            Some(1)
        );
        let cyclic = quick("var a = {}; a.self = a; a");
        assert!(cyclic.error.unwrap().contains("refers to itself"));
        let many = quick("var out = []; for (var i = 0; i < 5000; i++) out.push({ i: i }); out");
        assert_eq!(many.documents.map(|d| d.len()), Some(MAX_SHOWN));
        assert!(
            many.output
                .contains("Showing the first 1000 of 5000 documents.")
        );
    }

    #[test]
    fn a_script_cannot_break_the_bridge() {
        for script in [
            "__mongsterCall('not json')",
            "__mongsterCall('[]')",
            "__mongsterCall(JSON.stringify({ op: 'nope' }))",
            "__mongsterCall(JSON.stringify({ op: 'find', coll: '', filter: 5 }))",
            "__mongsterCall()",
            "__mongsterCall(1, 2, 3)",
            "__mongsterPrint()",
            "__mongsterPrint({ toString: null })",
            "__mongsterShow = null; 1",
        ] {
            let _ = quick(script);
        }
        // Globals the shim made, overwritten.
        let outcome = quick("print = 5; db = null; ObjectId = 1; 1 + 1");
        assert_eq!(outcome.error, None);
        assert!(quick("db = null; db.products.find()").error.is_some());
    }

    #[test]
    fn a_server_that_is_not_there_is_an_error() {
        let started = Instant::now();
        let outcome = quick("db.products.findOne()");
        assert!(outcome.error.is_some());
        assert!(started.elapsed() < Duration::from_secs(10));
        let outcome = quick("try { db.products.findOne() } catch (e) { print('caught') }");
        assert_eq!(outcome.error, None);
        assert_eq!(outcome.output, "caught\n");
    }

    #[test]
    fn random_scripts_never_panic() {
        let tokens = [
            "var ",
            "x",
            "=",
            "1",
            ";",
            "(",
            ")",
            "{",
            "}",
            "[",
            "]",
            "'",
            "\"",
            "`",
            ".",
            ",",
            "print",
            "db",
            "products",
            "find",
            "toArray",
            "function",
            "return",
            "if",
            "else",
            "while",
            "for",
            "true",
            "null",
            "undefined",
            "new",
            "Date",
            "ObjectId",
            "throw",
            "+",
            "-",
            "*",
            "/",
            "%",
            "=>",
            "?",
            ":",
            "\n",
            " ",
            "é",
            "🚀",
            "\\",
            "${",
            "async",
            "await",
            "yield",
            "class",
            "this",
            "10n",
            "NaN",
            "/re/g",
            "try",
            "catch",
            "finally",
        ];
        let mut state = 0x1234_5678_9abc_def1u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..5_000 {
            let count = (next() % 25) as usize;
            let script: String = (0..count)
                .map(|_| tokens[(next() % tokens.len() as u64) as usize])
                .collect();
            let _ = is_single_query(&script);
            // Spinning ones are stopped after a moment.
            let cancel = Arc::new(AtomicBool::new(false));
            let stopper = cancel.clone();
            let guard = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                stopper.store(true, Ordering::Relaxed);
            });
            let _ = run(offline(), "test".into(), &script, cancel);
            drop(guard);
        }
    }

    #[test]
    fn is_single_query_on_odd_text() {
        for text in [
            "",
            "db",
            "db.",
            "db.a.find('",
            "db.a.find(\"\\\"\")",
            "db.a.find(`;`)",
            "db.a.find({})\n;",
            "db.a.find(/;/)",
            "db.a.find({ a: '\\';' })",
            "\u{0}",
            "db.🚀.find()",
        ] {
            let _ = is_single_query(text);
        }
        assert!(is_single_query("db.a.find({})\n;"));
        assert!(is_single_query("db.getCollection('a').find({})"));
        assert!(!is_single_query("db.getSiblingDB('x').a.find({})"));
        assert!(!is_single_query("db.getCollection(name).find({})"));
    }

    /// Every operation and the server's errors, against a real server.
    #[test]
    fn every_operation_against_a_server() {
        let Ok(uri) = std::env::var("MONGSTER_TEST_URI") else {
            return;
        };
        let (client, _) = match super::super::mongo::connect(&uri, None) {
            Ok(connected) => connected,
            Err(error) => panic!("cannot connect to {uri}: {}", error.detail),
        };
        let db = "mongster_script_ops".to_owned();
        let run = |script: &str| {
            let outcome = super::run(client.clone(), db.clone(), script, Arc::default());
            (
                outcome.output.clone(),
                outcome.error.clone(),
                outcome.documents.clone(),
            )
        };
        let ok = |script: &str| {
            let (output, error, _) = run(script);
            assert_eq!(error, None, "{script}\n{output}");
            output
        };
        let fails = |script: &str| {
            let (_, error, _) = run(script);
            error.unwrap_or_else(|| panic!("{script} gave no error"))
        };
        ok("db.runCommand({ dropDatabase: 1 })");
        // The server's version: some operations are newer than the oldest
        // server Mongster connects to (MongoDB 4.0).
        let version = ok("print(db.runCommand({ buildInfo: 1 }).version)");
        let mut parts = version
            .trim()
            .split('.')
            .map(|part| part.parse::<u32>().unwrap_or(0));
        let server = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        // Writes and their answers.
        assert_eq!(
            ok(
                "var r = db.t.insertMany([{ _id: 1, n: 1 }, { _id: 2, n: 2 }, { _id: 3, n: 3 }]); print(r.insertedIds.length)"
            ),
            "3\n"
        );
        assert_eq!(
            ok(
                "print(db.t.updateOne({ _id: 9 }, { $set: { n: 9 } }, { upsert: true }).upsertedId)"
            ),
            "9\n"
        );
        assert_eq!(
            ok("print(db.t.updateMany({}, { $inc: { n: 10 } }).modifiedCount)"),
            "4\n"
        );
        // An update with a pipeline needs MongoDB 4.2; an older server's
        // refusal comes back as the script's error.
        let pipeline_update = "print(db.t.updateOne({ _id: 1 }, [{ $set: { p: { $add: ['$n', 1] } } }]).modifiedCount)";
        if server >= (4, 2) {
            assert_eq!(ok(pipeline_update), "1\n");
        } else {
            assert!(fails(pipeline_update).contains("wrong type"));
        }
        assert_eq!(
            ok("print(db.t.replaceOne({ _id: 2 }, { n: 0 }).matchedCount)"),
            "1\n"
        );
        assert_eq!(
            ok(
                "print(db.t.deleteOne({ _id: 3 }).deletedCount, db.t.deleteMany({ n: { $gt: 100 } }).deletedCount)"
            ),
            "1 0\n"
        );
        // Reads.
        assert_eq!(
            ok("print(db.t.countDocuments(), db.t.estimatedDocumentCount(), db.t.count({ n: 0 }))"),
            "3 3 1\n"
        );
        assert_eq!(
            ok("print(db.t.distinct('n').sort(function (a, b) { return a - b; }))"),
            "[ 0, 11, 19 ]\n"
        );
        assert_eq!(
            ok("print(db.t.find().sort({ _id: -1 }).skip(1).limit(1).toArray()[0]._id)"),
            "2\n"
        );
        assert_eq!(
            ok(
                "print(db.t.find({}, { _id: 1 }).toArray().map(function (d) { return Object.keys(d).length; }))"
            ),
            "[ 1, 1, 1 ]\n"
        );
        assert_eq!(
            ok(
                "var c = db.t.find().sort({ _id: 1 }); var s = 0; while (c.hasNext()) s += c.next()._id; print(s, c.hasNext())"
            ),
            "12 false\n"
        );
        assert_eq!(
            ok(
                "var n = 0; db.t.find().forEach(function () { n++; }); print(n, db.t.find().itcount(), db.t.find().size(), db.t.find({ n: 0 }).count())"
            ),
            "3 3 3 1\n"
        );
        assert_eq!(
            ok(
                "print(db.t.aggregate([{ $group: { _id: null, s: { $sum: '$n' } } }]).toArray()[0].s)"
            ),
            "30\n"
        );
        assert_eq!(
            ok("print(db.t.aggregate({ $match: { n: 0 } }).toArray().length)"),
            "1\n"
        );
        assert_eq!(ok("print(db.t.findOne({ _id: 404 }))"), "null\n");
        assert_eq!(
            ok("print(db.getSiblingDB('mongster_script_ops').t.countDocuments())"),
            "3\n"
        );
        assert_eq!(
            ok("print(db.runCommand('ping').ok, db.adminCommand({ ping: 1 }).ok)"),
            "1 1\n"
        );
        assert!(ok("print(db.getCollectionNames())").contains("\"t\""));
        assert_eq!(ok("db['t'].countDocuments()"), "3\n");
        // Values that survive the trip.
        let text = ok(r#"
            var big = "x".repeat(4 * 1024 * 1024);
            var odd = "é 🚀 \u0001 \" \\ ' ` ${x} \n line";
            db.v.insertOne({ _id: "v", big: big, odd: odd, neg: -0, max: 9007199254740991,
                             float: 0.1 + 0.2, nested: { a: [[1], [2, [3]]] }, empty: {}, list: [],
                             when: new Date(0), re: /a.b/i, long: NumberLong("9223372036854775807") });
            var back = db.v.findOne({ _id: "v" });
            print(back.big.length === big.length, back.odd === odd, back.float, back.max,
                  back.when.getTime(), back.re.source, back.re.flags, back.long.value,
                  JSON.stringify(back.nested), Object.keys(back.empty).length);
        "#);
        assert_eq!(
            text,
            "true true 0.30000000000000004 9007199254740991 0 a.b i 9223372036854775807 {\"a\":[[1],[2,[3]]]} 0\n"
        );
        // The server's refusals arrive as errors, and try/catch sees them.
        assert!(fails("db.t.insertOne({ _id: 1 }); db.t.insertOne({ _id: 1 })").contains("E11000"));
        assert!(!fails("db.t.updateOne({}, { notAnOperator: 1 })").is_empty());
        assert!(!fails("db.t.find({ $where: 'sleep(' }).toArray()").is_empty());
        assert!(!fails("db.t.aggregate([{ $nope: 1 }])").is_empty());
        assert!(!fails("db.getCollection('bad$name').insertOne({})").is_empty());
        assert!(!fails("db.getSiblingDB('bad/db').t.findOne()").is_empty());
        assert!(!fails("db.t.insertOne({ when: new Date(NaN) })").is_empty());
        assert!(!fails("db.t.insertOne({ n: NumberLong('abc') })").is_empty());
        assert!(!fails("db.t.insertOne({ s: 'x'.repeat(17 * 1024 * 1024) })").is_empty());
        assert!(!fails("db.runCommand({ notACommand: 1 })").is_empty());
        assert_eq!(
            ok(
                "try { db.t.insertOne({ _id: 1 }) } catch (e) { print('caught:', e.message.indexOf('E11000') >= 0) }"
            ),
            "caught: true\n"
        );
        // A cursor's first batch; an array's first thousand.
        ok(
            "var docs = []; for (var i = 0; i < 1500; i++) docs.push({ i: i }); db.many.insertMany(docs)",
        );
        let (_, _, shown) = run("db.many.find()");
        assert_eq!(shown.map(|d| d.len()), Some(SHOWN as usize));
        let (output, _, shown) = run("db.many.find().toArray()");
        assert_eq!(shown.map(|d| d.len()), Some(MAX_SHOWN));
        assert!(output.contains("of 1500 documents"));
        let (_, _, shown) = run("db.many.find().limit(7)");
        assert_eq!(shown.map(|d| d.len()), Some(7));
        let (_, _, shown) = run("db.many.findOne({ i: 3 })");
        assert_eq!(shown.map(|d| d.len()), Some(1));
        ok("db.runCommand({ dropDatabase: 1 })");
    }
}
