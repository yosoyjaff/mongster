//! BSON for people: the shell syntax both query inputs accept, the text the
//! Text and JSON views print, and the rows the Tree and List views draw.
use mongodb::bson::{Bson, Document};
use std::collections::HashSet;

use super::settings::Style;

/// What a shell line runs on the collection.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum ShellKind {
    #[default]
    Find,
    /// `findOne(…)`: the first match only.
    FindOne,
    /// `count()`, `countDocuments(…)` or `estimatedDocumentCount()`.
    Count,
    /// `aggregate([…])`, with its stages.
    Aggregate(Vec<Document>),
    /// `distinct('field', filter)`.
    Distinct(String),
}

/// What a shell query asks for.
#[derive(Default)]
pub(crate) struct ShellQuery {
    pub kind: ShellKind,
    pub filter: Document,
    pub projection: Option<Document>,
    pub sort: Option<Document>,
    pub collation: Option<Document>,
    /// An index's keys, or its name.
    pub hint: Option<Bson>,
    pub max_time_ms: Option<u64>,
    pub skip: Option<u64>,
    pub limit: Option<i64>,
}

/// The query Mongster's shell line holds for a collection.
pub(crate) fn default_shell_query(collection: &str) -> String {
    format!(
        "db.getCollection('{}').find({{}})",
        collection.replace('\'', "\\'")
    )
}

/// The collection a shell line runs on: `db.getCollection('name')`,
/// `db['name']` or `db.name`, before the call on it. None for a bare
/// filter or pipeline, or a line that names no collection.
pub(crate) fn shell_collection(text: &str) -> Option<String> {
    let text = strip_comments(text);
    let rest = text.trim().strip_prefix("db")?.trim_start();
    // A quoted name, as `getCollection(` and `db[` take it.
    let quoted = |rest: &str, close: char| -> Option<String> {
        let mut chars = rest.trim_start().chars();
        let quote = chars.next().filter(|c| matches!(c, '\'' | '"' | '`'))?;
        let mut name = String::new();
        loop {
            match chars.next()? {
                '\\' => name.push(chars.next()?),
                c if c == quote => break,
                c => name.push(c),
            }
        }
        chars
            .as_str()
            .trim_start()
            .starts_with(close)
            .then_some(name)
    };
    let name = if let Some(rest) = rest.strip_prefix('[') {
        quoted(rest, ']')?
    } else {
        let rest = rest.strip_prefix('.')?.trim_start();
        if let Some(call) = rest.strip_prefix("getCollection") {
            quoted(call.trim_start().strip_prefix('(')?, ')')?
        } else {
            let end = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                .unwrap_or(rest.len());
            // `db.name.find(…)`: a name followed by `(` is one of db's
            // own methods.
            rest[end..]
                .trim_start()
                .starts_with('.')
                .then(|| rest[..end].to_owned())?
        }
    };
    (!name.is_empty()).then_some(name)
}

/// Reads Mongster's shell line, the way the shell would run it against the
/// open collection:
///
/// - `find(filter, projection)` with any of `.sort()`, `.skip()`,
///   `.limit()`, `.projection()`, `.hint()`, `.collation()`,
///   `.maxTimeMS()` and `.count()` after it;
/// - `findOne(…)`, `count(…)`, `countDocuments(…)`,
///   `estimatedDocumentCount()`, `distinct('field', filter)` and
///   `aggregate([…])`.
///
/// A bare object is read as the filter and a bare array as a pipeline.
pub(crate) fn parse_shell_query(text: &str) -> Result<ShellQuery, String> {
    let text = strip_comments(text);
    let text = text.trim().trim_end_matches(';').trim();
    let mut query = ShellQuery::default();
    if text.is_empty() {
        return Ok(query);
    }
    if text.starts_with('{') {
        query.filter = parse_object(text)?;
        return Ok(query);
    }
    if text.starts_with('[') {
        query.kind = ShellKind::Aggregate(parse_pipeline(text)?);
        return Ok(query);
    }
    let arguments = |call: &str| call_arguments(text, call).map(|args| split_top_level(&args));
    let object = |part: Option<&String>| -> Result<Option<Document>, String> {
        match part.filter(|part| !part.trim().is_empty()) {
            Some(part) => parse_object(part).map(Some),
            None => Ok(None),
        }
    };
    if let Some(parts) = arguments(".aggregate(") {
        let stages = parts
            .first()
            .map_or(Ok(Vec::new()), |part| parse_pipeline(part))?;
        query.kind = ShellKind::Aggregate(stages);
        if let Some(options) = object(parts.get(1))?
            && let Some(ms) = options.get("maxTimeMS").and_then(as_u64)
        {
            query.max_time_ms = Some(ms);
        }
        return Ok(query);
    }
    if let Some(parts) = arguments(".distinct(") {
        let field = match parts.first().map(|part| parse_value(part)) {
            Some(Ok(Bson::String(field))) => field,
            _ => return Err("distinct() needs a field name: distinct('field')".to_owned()),
        };
        query.kind = ShellKind::Distinct(field);
        query.filter = object(parts.get(1))?.unwrap_or_default();
        return Ok(query);
    }
    if text.contains(".estimatedDocumentCount(") {
        query.kind = ShellKind::Count;
        return Ok(query);
    }
    let find = arguments(".find(");
    if find.is_none()
        && let Some(parts) = arguments(".countDocuments(").or_else(|| arguments(".count("))
    {
        query.kind = ShellKind::Count;
        query.filter = object(parts.first())?.unwrap_or_default();
        return Ok(query);
    }
    let parts = match (find, arguments(".findOne(")) {
        (Some(parts), _) => parts,
        (None, Some(parts)) => {
            query.kind = ShellKind::FindOne;
            parts
        }
        (None, None) => {
            return Err(
                "Mongster runs find, findOne, count, countDocuments, distinct and \
                 aggregate: db.getCollection('name').find({ field: 'value' })"
                    .to_owned(),
            );
        }
    };
    query.filter = object(parts.first())?.unwrap_or_default();
    query.projection = object(parts.get(1))?;
    if let Some(projection) = arguments(".projection(") {
        query.projection = object(projection.first())?;
    }
    if let Some(sort) = arguments(".sort(") {
        query.sort = object(sort.first())?;
    }
    if let Some(collation) = arguments(".collation(") {
        query.collation = object(collation.first())?;
    }
    if let Some(hint) = arguments(".hint(") {
        query.hint = match hint.first().map(|part| parse_value(part)).transpose()? {
            Some(hint @ (Bson::Document(_) | Bson::String(_))) => Some(hint),
            Some(_) => return Err("hint() needs an index's keys or its name.".to_owned()),
            None => None,
        };
    }
    let number = |call: &str, name: &str| -> Result<Option<u64>, String> {
        let Some(parts) = arguments(call) else {
            return Ok(None);
        };
        let text = parts.first().map_or("", |part| part.trim());
        text.parse()
            .map(Some)
            .map_err(|_| format!("{name}() needs a whole number, not {text}"))
    };
    query.skip = number(".skip(", "skip")?;
    query.max_time_ms = number(".maxTimeMS(", "maxTimeMS")?;
    if let Some(parts) = arguments(".limit(") {
        let text = parts.first().map_or("", |part| part.trim());
        // The shell reads a negative limit as that many, in one batch.
        let limit: i64 = text
            .parse()
            .map_err(|_| format!("limit() needs a number, not {text}"))?;
        query.limit = Some(limit.abs());
    }
    if call_arguments(text, ".count(").is_some() {
        query.kind = ShellKind::Count;
    }
    Ok(query)
}

fn as_u64(value: &Bson) -> Option<u64> {
    match value {
        Bson::Int32(n) => u64::try_from(*n).ok(),
        Bson::Int64(n) => u64::try_from(*n).ok(),
        Bson::Double(n) if *n >= 0. => Some(*n as u64),
        _ => None,
    }
}

/// Reads an object typed the way the shell types it — unquoted keys,
/// single quotes, `ObjectId('…')`, `ISODate('…')`, `/regex/i` — or as
/// plain JSON. Empty means everything.
pub(crate) fn parse_object(text: &str) -> Result<Document, String> {
    match parse_value(text)? {
        Bson::Document(document) => Ok(document),
        Bson::Null => Ok(Document::new()),
        _ => Err("The query must be an object, like { field: 'value' }.".to_owned()),
    }
}

/// An aggregation pipeline: an array of stages, or one stage alone.
pub(crate) fn parse_pipeline(text: &str) -> Result<Vec<Document>, String> {
    match parse_value(text)? {
        Bson::Array(stages) => stages
            .into_iter()
            .map(|stage| match stage {
                Bson::Document(stage) => Ok(stage),
                _ => Err("Each stage of a pipeline is an object, like { $match: {} }.".to_owned()),
            })
            .collect(),
        Bson::Document(stage) => Ok(vec![stage]),
        Bson::Null => Ok(Vec::new()),
        _ => Err("A pipeline is an array of stages: [{ $match: {} }]".to_owned()),
    }
}

/// Any value in the shell's syntax. Empty reads as null.
pub(crate) fn parse_value(text: &str) -> Result<Bson, String> {
    let text = strip_comments(text);
    let text = text.trim();
    if text.is_empty() {
        return Ok(Bson::Null);
    }
    let json = shell_to_json(text)?;
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| format!("Invalid query: {error}"))?;
    Bson::try_from(value).map_err(|error| format!("Invalid query: {error}"))
}

/// Drops `// line` and `/* block */` comments outside strings.
fn strip_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match (c, chars.get(i + 1)) {
            ('\'' | '"', _) => {
                quote = Some(c);
                out.push(c);
                i += 1;
            }
            ('/', Some('/')) => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            ('/', Some('*')) => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
                out.push(' ');
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// The text between the parentheses of the first `name(` call outside a
/// string.
fn call_arguments(text: &str, call: &str) -> Option<String> {
    let start = find_outside_strings(text, call)? + call.len();
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (offset, c) in text[start..].char_indices() {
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
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(text[start..start + offset].to_owned());
                }
            }
            _ => {}
        }
    }
    None
}

/// Where `needle` first appears outside a quoted string.
fn find_outside_strings(text: &str, needle: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, c) in text.char_indices() {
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
        if c == '\'' || c == '"' {
            quote = Some(c);
        } else if text[index..].starts_with(needle) {
            return Some(index);
        }
    }
    None
}

/// Splits call arguments at the commas outside any brackets or quotes.
fn split_top_level(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in text.chars() {
        if let Some(q) = quote {
            current.push(c);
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
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(c);
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
}

/// Rewrites shell syntax as Extended JSON: quotes bare keys, turns single
/// quotes double, drops trailing commas, reads `/regex/flags` and spells
/// the shell's helpers (`ObjectId`, `ISODate`, `NumberLong`, …) as their
/// `$` forms.
fn shell_to_json(text: &str) -> Result<String, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 16);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' | '"' => {
                let (string, next) = read_string(&chars, i)?;
                out.push_str(&serde_json::to_string(&string).unwrap_or_default());
                i = next;
            }
            ',' => {
                // A trailing comma before a closing bracket is dropped.
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if j < chars.len() && (chars[j] == '}' || chars[j] == ']') {
                    i += 1;
                    continue;
                }
                out.push(',');
                i += 1;
            }
            // A regular expression literal where a value goes.
            '/' if matches!(
                out.trim_end().chars().next_back(),
                None | Some(':' | '[' | ',' | '(')
            ) =>
            {
                let (pattern, flags, next) = read_regex(&chars, i)?;
                out.push_str(&regex_json(&pattern, &flags));
                i = next;
            }
            c if c.is_alphabetic() || c == '_' || c == '$' => {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_alphanumeric()
                        || chars[i] == '_'
                        || chars[i] == '$'
                        // A dotted path, `address.city`, as a bare key.
                        || (chars[i] == '.'
                            && chars.get(i + 1).is_some_and(|c| c.is_alphanumeric() || *c == '_')))
                {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let mut j = i;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                let next = chars.get(j).copied();
                if next == Some(':') {
                    // A bare key.
                    out.push_str(&serde_json::to_string(&word).unwrap_or_default());
                } else if word == "new" {
                    // `new Date(…)` reads as `Date(…)`.
                } else if next == Some('(') {
                    let (arguments, after) = read_call(&chars, j)?;
                    out.push_str(&helper(&word, &arguments)?);
                    i = after;
                } else {
                    match word.as_str() {
                        "true" | "false" | "null" => out.push_str(&word),
                        "undefined" => out.push_str("null"),
                        "MinKey" => out.push_str("{\"$minKey\":1}"),
                        "MaxKey" => out.push_str("{\"$maxKey\":1}"),
                        "Infinity" | "NaN" => {
                            let negative = out.ends_with('-');
                            if negative {
                                out.pop();
                            }
                            let sign = if negative { "-" } else { "" };
                            out.push_str(&format!("{{\"$numberDouble\":\"{sign}{word}\"}}"));
                        }
                        _ => return Err(format!("{word} is not a value the query knows.")),
                    }
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    Ok(out)
}

/// A quoted string starting at `start`, and the index after it.
fn read_string(chars: &[char], start: usize) -> Result<(String, usize), String> {
    let quote = chars[start];
    let mut string = String::new();
    let mut i = start + 1;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            let escaped = chars[i + 1];
            string.push(match escaped {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            });
            i += 2;
            continue;
        }
        if c == quote {
            return Ok((string, i + 1));
        }
        string.push(c);
        i += 1;
    }
    Err("A string in the query is never closed.".to_owned())
}

/// A `/pattern/flags` literal starting at `start`: the pattern as written,
/// its flags, and the index after it.
fn read_regex(chars: &[char], start: usize) -> Result<(String, String, usize), String> {
    let mut pattern = String::new();
    let mut i = start + 1;
    let mut class = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            // `\/` is a slash; any other escape stays for the regex.
            if chars[i + 1] != '/' {
                pattern.push('\\');
            }
            pattern.push(chars[i + 1]);
            i += 2;
            continue;
        }
        match c {
            '[' => class = true,
            ']' => class = false,
            '/' if !class => {
                let mut flags = String::new();
                i += 1;
                while i < chars.len() && chars[i].is_ascii_alphabetic() {
                    flags.push(chars[i]);
                    i += 1;
                }
                return Ok((pattern, flags, i));
            }
            '\n' => break,
            _ => {}
        }
        pattern.push(c);
        i += 1;
    }
    Err("A regular expression in the query is never closed.".to_owned())
}

/// A regular expression as Extended JSON, with the flags MongoDB knows,
/// in the order it wants them.
fn regex_json(pattern: &str, flags: &str) -> String {
    let mut options: Vec<char> = flags.chars().filter(|c| "imsux".contains(*c)).collect();
    options.sort_unstable();
    options.dedup();
    let options: String = options.into_iter().collect();
    format!(
        "{{\"$regularExpression\":{{\"pattern\":{},\"options\":{}}}}}",
        serde_json::to_string(pattern).unwrap_or_default(),
        serde_json::to_string(&options).unwrap_or_default()
    )
}

/// The arguments of a helper call whose `(` is at `open`, each unquoted,
/// and the index after its `)`.
fn read_call(chars: &[char], open: usize) -> Result<(Vec<String>, usize), String> {
    let mut depth = 0usize;
    let mut i = open;
    while i < chars.len() {
        match chars[i] {
            '\'' | '"' => {
                i = read_string(chars, i)?.1;
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    let inner: String = chars[open + 1..i].iter().collect();
                    let arguments = split_top_level(&inner)
                        .into_iter()
                        .map(|argument| {
                            let argument = argument.trim();
                            let quoted: Vec<char> = argument.chars().collect();
                            match quoted.first() {
                                Some('\'' | '"') => read_string(&quoted, 0).map(|(s, _)| s),
                                _ => Ok(argument.to_owned()),
                            }
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    return Ok((arguments, i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    Err("A call in the query is never closed.".to_owned())
}

/// A shell helper as Extended JSON.
fn helper(name: &str, arguments: &[String]) -> Result<String, String> {
    let first = arguments.first().map_or("", String::as_str);
    let quoted = |text: &str| serde_json::to_string(text).unwrap_or_default();
    let number = |text: &str, what: &str| -> Result<i64, String> {
        let text = text.trim();
        // Whole numbers past 2^53 lose digits as floats, so try them first.
        text.parse::<i64>()
            .ok()
            .or_else(|| {
                text.parse::<f64>()
                    .ok()
                    .filter(|n| n.fract() == 0.)
                    .map(|n| n as i64)
            })
            .ok_or_else(|| format!("{name}() needs {what}, not {text}"))
    };
    Ok(match name {
        "ObjectId" if first.is_empty() => {
            format!(
                "{{\"$oid\":\"{}\"}}",
                mongodb::bson::oid::ObjectId::new().to_hex()
            )
        }
        "ObjectId" => format!("{{\"$oid\":{}}}", quoted(first)),
        "ISODate" | "Date" => {
            let millis = if first.is_empty() {
                mongodb::bson::DateTime::now().timestamp_millis()
            } else if let Ok(millis) = first.parse::<i64>() {
                millis
            } else {
                date_millis(first)
                    .ok_or_else(|| format!("{first} is not a date ISODate() reads."))?
            };
            format!("{{\"$date\":{{\"$numberLong\":\"{millis}\"}}}}")
        }
        "NumberLong" => format!(
            "{{\"$numberLong\":\"{}\"}}",
            number(first, "a whole number")?
        ),
        "NumberInt" => format!(
            "{{\"$numberInt\":\"{}\"}}",
            number(first, "a whole number")?
        ),
        "NumberDecimal" => format!("{{\"$numberDecimal\":{}}}", quoted(first.trim())),
        "RegExp" => regex_json(first, arguments.get(1).map_or("", String::as_str)),
        "UUID" => {
            let hex: String = if first.is_empty() {
                format!("{:032x}", uuid_v4())
            } else {
                first.chars().filter(|c| *c != '-').collect()
            };
            let bytes = (0..hex.len())
                .step_by(2)
                .map(|at| {
                    hex.get(at..at + 2)
                        .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                })
                .collect::<Option<Vec<u8>>>()
                .filter(|bytes| bytes.len() == 16)
                .ok_or_else(|| format!("{first} is not a UUID."))?;
            binary_json(&bytes, 4)
        }
        "BinData" => {
            let subtype = number(first, "a subtype")?;
            let data = arguments.get(1).map_or("", String::as_str);
            use base64::Engine;
            base64::engine::general_purpose::STANDARD
                .decode(data)
                .map_err(|_| format!("BinData() needs base64 data, not {data}"))?;
            format!(
                "{{\"$binary\":{{\"base64\":{},\"subType\":\"{:02x}\"}}}}",
                quoted(data),
                subtype
            )
        }
        "HexData" => {
            let subtype = number(first, "a subtype")?;
            let hex = arguments.get(1).map_or("", String::as_str);
            let bytes = (0..hex.len())
                .step_by(2)
                .map(|at| {
                    hex.get(at..at + 2)
                        .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                })
                .collect::<Option<Vec<u8>>>()
                .ok_or_else(|| format!("HexData() needs hex data, not {hex}"))?;
            binary_json(&bytes, subtype as u8)
        }
        "Timestamp" => {
            let seconds = number(first, "seconds")?;
            let increment = number(arguments.get(1).map_or("0", String::as_str), "an increment")?;
            format!("{{\"$timestamp\":{{\"t\":{seconds},\"i\":{increment}}}}}")
        }
        "MinKey" => "{\"$minKey\":1}".to_owned(),
        "MaxKey" => "{\"$maxKey\":1}".to_owned(),
        other => return Err(format!("{other}() is not supported in a query.")),
    })
}

fn binary_json(bytes: &[u8], subtype: u8) -> String {
    use base64::Engine;
    format!(
        "{{\"$binary\":{{\"base64\":\"{}\",\"subType\":\"{subtype:02x}\"}}}}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

/// A random version 4 UUID, for `UUID()` with no argument.
fn uuid_v4() -> u128 {
    let bytes = mongodb::bson::oid::ObjectId::new().bytes();
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut value = seed
        ^ u128::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            bytes[8], bytes[9], bytes[10], bytes[11], 0x5e, 0xa1, 0x7c, 0x3d,
        ]);
    value = (value & !(0xf << 76)) | (0x4 << 76);
    (value & !(0x3 << 62)) | (0x2 << 62)
}

/// A date as the shell's `ISODate` reads it: RFC 3339, or a date and time
/// without a zone (read as UTC), or a date alone.
fn date_millis(text: &str) -> Option<i64> {
    let text = text.trim();
    if let Ok(date) = chrono::DateTime::parse_from_rfc3339(text) {
        return Some(date.timestamp_millis());
    }
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M",
    ] {
        let trimmed = text.trim_end_matches('Z');
        if let Ok(date) = chrono::NaiveDateTime::parse_from_str(trimmed, format) {
            return Some(date.and_utc().timestamp_millis());
        }
    }
    chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .ok()
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(|date| date.and_utc().timestamp_millis())
}

/// The type's name, as the classic Type column and Compass's chips write it.
pub(crate) fn type_name(value: &Bson) -> &'static str {
    match value {
        Bson::Double(_) => "Double",
        Bson::String(_) => "String",
        Bson::Document(_) => "Object",
        Bson::Array(_) => "Array",
        Bson::Binary(_) => "Binary",
        Bson::Undefined => "Undefined",
        Bson::ObjectId(_) => "ObjectId",
        Bson::Boolean(_) => "Boolean",
        Bson::DateTime(_) => "Date",
        Bson::Null => "Null",
        Bson::RegularExpression(_) => "Regex",
        Bson::JavaScriptCode(_) | Bson::JavaScriptCodeWithScope(_) => "Code",
        Bson::Int32(_) => "Int32",
        Bson::Timestamp(_) => "Timestamp",
        Bson::Int64(_) => "Int64",
        Bson::Decimal128(_) => "Decimal128",
        Bson::MinKey => "MinKey",
        Bson::MaxKey => "MaxKey",
        _ => "Other",
    }
}

/// Whether dates show in the computer's time zone rather than UTC: Settings →
/// Collections → Display dates in. Set whenever the settings change.
pub(crate) static LOCAL_DATES: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// A date as the views show it: RFC 3339 in UTC (`…Z`), or with the local
/// offset (`…-03:00`), which `ISODate` reads back as the same instant.
pub(crate) fn date_text(value: &mongodb::bson::DateTime) -> String {
    if LOCAL_DATES.load(std::sync::atomic::Ordering::Relaxed)
        && let Some(date) = chrono::DateTime::from_timestamp_millis(value.timestamp_millis())
    {
        return date
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%dT%H:%M:%S%.3f%:z")
            .to_string();
    }
    value
        .try_to_rfc3339_string()
        .unwrap_or_else(|_| value.timestamp_millis().to_string())
}

/// A value on one line: Mongster writes `ObjectId("…")` and bare strings,
/// Compass `ObjectId('…')` and quoted strings.
pub(crate) fn summary(value: &Bson, style: Style) -> String {
    let classic = style == Style::Classic;
    match value {
        Bson::String(text) => {
            let text = text.replace('\n', " ");
            if classic { text } else { format!("\"{text}\"") }
        }
        Bson::ObjectId(id) => {
            if classic {
                format!("ObjectId(\"{}\")", id.to_hex())
            } else {
                format!("ObjectId('{}')", id.to_hex())
            }
        }
        Bson::DateTime(date) => {
            if classic {
                format!("ISODate(\"{}\")", date_text(date))
            } else {
                date_text(date)
            }
        }
        Bson::Document(document) => {
            if classic {
                format!(
                    "{{ {} field{} }}",
                    document.len(),
                    if document.len() == 1 { "" } else { "s" }
                )
            } else {
                "Object".to_owned()
            }
        }
        Bson::Array(items) => {
            if classic {
                format!(
                    "[ {} element{} ]",
                    items.len(),
                    if items.len() == 1 { "" } else { "s" }
                )
            } else {
                format!("Array ({})", items.len())
            }
        }
        Bson::Null => "null".to_owned(),
        Bson::Boolean(value) => value.to_string(),
        Bson::Int32(value) => value.to_string(),
        Bson::Int64(value) => value.to_string(),
        Bson::Double(value) => value.to_string(),
        Bson::Decimal128(value) => value.to_string(),
        other => other.clone().into_relaxed_extjson().to_string(),
    }
}

/// How a value is inked: the role of the theme's syntax colour it takes.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Ink {
    Plain,
    Muted,
    Text,
    Number,
    Keyword,
}

pub(crate) fn ink(value: &Bson) -> Ink {
    match value {
        Bson::String(_) => Ink::Text,
        Bson::Int32(_) | Bson::Int64(_) | Bson::Double(_) | Bson::Decimal128(_) => Ink::Number,
        Bson::Boolean(_) | Bson::Null => Ink::Keyword,
        Bson::Document(_) | Bson::Array(_) => Ink::Muted,
        _ => Ink::Plain,
    }
}

/// One line of the Tree or List view.
pub(crate) struct Node {
    pub depth: usize,
    /// The path that names this node in the expanded set.
    pub path: String,
    pub key: String,
    pub value: String,
    pub type_name: &'static str,
    pub ink: Ink,
    pub expandable: bool,
    pub expanded: bool,
}

/// Flattens a document's fields into the lines on screen: a nested object
/// or array shows its children only while its path is expanded.
pub(crate) fn flatten(
    document: &Document,
    path: &str,
    depth: usize,
    style: Style,
    expanded: &HashSet<String>,
    out: &mut Vec<Node>,
) {
    for (key, value) in document {
        push_node(
            key,
            value,
            &format!("{path}.{key}"),
            depth,
            style,
            expanded,
            out,
        );
    }
}

fn push_node(
    key: &str,
    value: &Bson,
    path: &str,
    depth: usize,
    style: Style,
    expanded: &HashSet<String>,
    out: &mut Vec<Node>,
) {
    let expandable = matches!(value, Bson::Document(d) if !d.is_empty())
        || matches!(value, Bson::Array(a) if !a.is_empty());
    let open = expandable && expanded.contains(path);
    out.push(Node {
        depth,
        path: path.to_owned(),
        key: key.to_owned(),
        value: summary(value, style),
        type_name: type_name(value),
        ink: ink(value),
        expandable,
        expanded: open,
    });
    if !open {
        return;
    }
    match value {
        Bson::Document(document) => flatten(document, path, depth + 1, style, expanded, out),
        Bson::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                let label = if style == Style::Classic {
                    format!("[{index}]")
                } else {
                    index.to_string()
                };
                push_node(
                    &label,
                    item,
                    &format!("{path}.{index}"),
                    depth + 1,
                    style,
                    expanded,
                    out,
                );
            }
        }
        _ => {}
    }
}

/// Mongster's Text view: `/* n */` over each document, written the way the
/// shell prints it, four spaces deep.
pub(crate) fn shell_text(documents: &[Document], first: u64) -> Vec<String> {
    let mut lines = Vec::new();
    for (index, document) in documents.iter().enumerate() {
        lines.push(format!("/* {} */", first + index as u64));
        let mut text = String::new();
        write_shell(&Bson::Document(document.clone()), 0, &mut text);
        lines.extend(text.lines().map(str::to_owned));
        lines.push(String::new());
    }
    lines
}

/// A value written the way the shell prints it: what Copy Value copies and
/// what the document dialog edits. A string copies bare, as Mongster does.
pub(crate) fn shell_value(value: &Bson) -> String {
    if let Bson::String(text) = value {
        return text.clone();
    }
    let mut out = String::new();
    write_shell(value, 0, &mut out);
    out
}

/// The value at a field path (`address.city`, `tags.0`) inside a document.
pub(crate) fn value_at<'a>(document: &'a Document, path: &[String]) -> Option<&'a Bson> {
    let (first, rest) = path.split_first()?;
    let mut value = document.get(first)?;
    for segment in rest {
        value = match value {
            Bson::Document(inner) => inner.get(segment)?,
            Bson::Array(items) => items.get(segment.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(value)
}

fn write_shell(value: &Bson, depth: usize, out: &mut String) {
    let indent = "    ".repeat(depth + 1);
    let close = "    ".repeat(depth);
    match value {
        Bson::Document(document) if !document.is_empty() => {
            out.push_str("{\n");
            let last = document.len() - 1;
            for (index, (key, value)) in document.iter().enumerate() {
                out.push_str(&format!("{indent}\"{key}\" : "));
                write_shell(value, depth + 1, out);
                out.push_str(if index == last { "\n" } else { ",\n" });
            }
            out.push_str(&format!("{close}}}"));
        }
        Bson::Array(items) if !items.is_empty() => {
            out.push_str("[\n");
            let last = items.len() - 1;
            for (index, item) in items.iter().enumerate() {
                out.push_str(&indent);
                write_shell(item, depth + 1, out);
                out.push_str(if index == last { "\n" } else { ",\n" });
            }
            out.push_str(&format!("{close}]"));
        }
        Bson::Document(_) => out.push_str("{}"),
        Bson::Array(_) => out.push_str("[]"),
        Bson::String(text) => out.push_str(&serde_json::to_string(text).unwrap_or_default()),
        Bson::Int64(value) => out.push_str(&format!("NumberLong({value})")),
        Bson::Decimal128(value) => out.push_str(&format!("NumberDecimal(\"{value}\")")),
        // A regular expression as the shell's literal, `/^garc/i`.
        Bson::RegularExpression(regex) => {
            out.push('/');
            out.push_str(&regex.pattern.replace('/', "\\/"));
            out.push('/');
            out.push_str(&regex.options);
        }
        other => out.push_str(&summary(other, Style::Classic)),
    }
}

/// A value the way the shell writes it, on one line: what a filter built
/// from a right-click puts in the query.
pub(crate) fn compact_shell(value: &Bson) -> String {
    let text = shell_value(value);
    let mut out = String::with_capacity(text.len());
    let mut lines = text.lines();
    if let Some(first) = lines.next() {
        out.push_str(first);
    }
    for line in lines {
        out.push(' ');
        out.push_str(line.trim_start());
    }
    out
}

/// The shell line with its find's filter replaced by `filter`; a line
/// that runs no find becomes a find of the collection with it.
pub(crate) fn with_filter(text: &str, filter: &str, collection: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.starts_with('{') {
        return filter.to_owned();
    }
    if let Some(open) = find_outside_strings(text, ".find(") {
        let start = open + ".find(".len();
        let mut depth = 0usize;
        let mut quote: Option<char> = None;
        let mut escaped = false;
        for (offset, c) in text[start..].char_indices() {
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
                '(' | '{' | '[' => depth += 1,
                ')' | ',' if depth == 0 => {
                    let end = start + offset;
                    return format!("{}{filter}{}", &text[..start], &text[end..]);
                }
                ')' | '}' | ']' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    format!(
        "db.getCollection('{}').find({filter})",
        collection.replace('\'', "\\'")
    )
}

/// The path a filter on a field uses: array positions left out, since
/// `items.product` matches the field in any element of `items`.
pub(crate) fn filter_path(path: &[String]) -> String {
    path.iter()
        .filter(|segment| segment.parse::<usize>().is_err())
        .cloned()
        .collect::<Vec<_>>()
        .join(".")
}

/// A regular expression that matches `text` literally.
pub(crate) fn literal_regex(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\^$.|?*+()[]{}/".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The Insert dialog's starting document: the fields of the document that
/// holds the most of them, every value blank (`''` for text, `null` for
/// the rest, one blank element for an array of objects), and the dotted
/// paths those fields have. None when there is no document to go by.
pub(crate) fn blank_template(documents: &[Document]) -> Option<(Document, Vec<String>)> {
    fn count(document: &Document) -> usize {
        document
            .values()
            .map(|value| match value {
                Bson::Document(inner) => 1 + count(inner),
                _ => 1,
            })
            .sum()
    }
    fn blank(value: &Bson) -> Bson {
        match value {
            Bson::Document(inner) => Bson::Document(
                inner
                    .iter()
                    .map(|(key, value)| (key.clone(), blank(value)))
                    .collect(),
            ),
            Bson::Array(items) => match items.first() {
                Some(first @ Bson::Document(_)) => Bson::Array(vec![blank(first)]),
                _ => Bson::Array(Vec::new()),
            },
            Bson::String(_) => Bson::String(String::new()),
            _ => Bson::Null,
        }
    }
    fn paths(document: &Document, prefix: &str, out: &mut Vec<String>) {
        for (key, value) in document {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            match value {
                Bson::Document(inner) if !inner.is_empty() => paths(inner, &path, out),
                _ => out.push(path),
            }
        }
    }
    let richest = documents.iter().max_by_key(|document| count(document))?;
    let mut template = Document::new();
    for (key, value) in richest {
        // The server gives a new document its own `_id`.
        if key != "_id" {
            template.insert(key.clone(), blank(value));
        }
    }
    let mut required = Vec::new();
    paths(&template, "", &mut required);
    Some((template, required))
}

/// Whether a required field is left unfilled: absent, `null`, empty text,
/// an empty array, or an object or array with an unfilled value inside.
pub(crate) fn unfilled(value: Option<&Bson>) -> bool {
    match value {
        None | Some(Bson::Null) => true,
        Some(Bson::String(text)) => text.trim().is_empty(),
        Some(Bson::Array(items)) => {
            items.is_empty() || items.iter().any(|item| unfilled(Some(item)))
        }
        Some(Bson::Document(inner)) => {
            inner.is_empty() || inner.values().any(|value| unfilled(Some(value)))
        }
        Some(_) => false,
    }
}

/// Where each key of an object typed in the shell's syntax sits: its dotted
/// path, then the byte range from the key to the end of its line. Keys
/// inside arrays are left out.
pub(crate) fn key_positions(text: &str) -> std::collections::HashMap<String, (usize, usize)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let line_end = |at: usize| text[at..].find('\n').map_or(text.len(), |n| at + n);
    let mut out = std::collections::HashMap::new();
    // Each open bracket: the path of an object, or None for an array (or
    // anything inside one).
    let mut stack: Vec<Option<String>> = Vec::new();
    let mut last_key: Option<String> = None;
    let mut i = 0;
    while i < chars.len() {
        let (at, c) = chars[i];
        let word = if c == '"' || c == '\'' {
            let mut j = i + 1;
            let mut word = String::new();
            while j < chars.len() && chars[j].1 != c {
                if chars[j].1 == '\\' {
                    j += 1;
                }
                if let Some((_, ch)) = chars.get(j) {
                    word.push(*ch);
                }
                j += 1;
            }
            Some((word, j + 1))
        } else if c.is_alphabetic() || c == '_' || c == '$' {
            let mut j = i;
            let mut word = String::new();
            while j < chars.len()
                && (chars[j].1.is_alphanumeric() || matches!(chars[j].1, '_' | '$'))
            {
                word.push(chars[j].1);
                j += 1;
            }
            Some((word, j))
        } else {
            None
        };
        if let Some((word, after)) = word {
            let mut j = after;
            while j < chars.len() && chars[j].1.is_whitespace() {
                j += 1;
            }
            if chars.get(j).is_some_and(|(_, c)| *c == ':')
                && let Some(Some(prefix)) = stack.last()
            {
                let path = if prefix.is_empty() {
                    word
                } else {
                    format!("{prefix}.{word}")
                };
                out.insert(path.clone(), (at, line_end(at)));
                last_key = Some(path);
            }
            i = after.max(i + 1);
            continue;
        }
        match c {
            '{' => {
                let prefix = match stack.last() {
                    None => Some(String::new()),
                    Some(Some(_)) => last_key.take(),
                    Some(None) => None,
                };
                stack.push(prefix);
            }
            '[' => {
                stack.push(None);
                last_key = None;
            }
            '}' | ']' => {
                stack.pop();
                last_key = None;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Compass's JSON view: each document as Extended JSON, two spaces deep.
pub(crate) fn json_text(document: &Document) -> Vec<String> {
    let value = Bson::Document(document.clone()).into_relaxed_extjson();
    serde_json::to_string_pretty(&value)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_shell_query_classic_types() {
        let query = parse_shell_query(
            "db.getCollection('users').find({ name: 'Ana', _id: ObjectId('5f1d7f1c9b1e8a3d4c2b1a00') }, {name: 1}).sort({age: -1}).skip(5).limit(10)",
        )
        .unwrap();
        assert_eq!(query.filter.get_str("name").unwrap(), "Ana");
        assert!(query.filter.get_object_id("_id").is_ok());
        assert_eq!(query.projection.unwrap().get_i32("name").unwrap(), 1);
        assert_eq!(query.sort.unwrap().get_i32("age").unwrap(), -1);
        assert_eq!(query.skip, Some(5));
        assert_eq!(query.limit, Some(10));
    }

    #[test]
    fn reads_plain_json_and_trailing_commas() {
        let filter = parse_object("{\"a\": [1, 2,], 'b': true,}").unwrap();
        assert_eq!(filter.get_array("a").unwrap().len(), 2);
        assert!(filter.get_bool("b").unwrap());
    }

    #[test]
    fn an_empty_find_reads_everything() {
        let query = parse_shell_query(&default_shell_query("users")).unwrap();
        assert!(query.filter.is_empty());
        assert!(query.sort.is_none());
    }

    #[test]
    fn reads_regex_literals_and_comments() {
        let query = parse_shell_query(
            "db.getCollection('orders').find({ // the Garcías\n 'customer.lastName': /^garc/i, notes: { $regex: /llamar\\/antes/ } /* open */ })",
        )
        .unwrap();
        let Some(Bson::RegularExpression(regex)) = query.filter.get("customer.lastName") else {
            panic!("not a regex: {:?}", query.filter);
        };
        assert_eq!(regex.pattern, "^garc");
        assert_eq!(regex.options, "i");
        let notes = query.filter.get_document("notes").unwrap();
        let Some(Bson::RegularExpression(regex)) = notes.get("$regex") else {
            panic!("not a regex: {notes:?}");
        };
        assert_eq!(regex.pattern, "llamar/antes");
    }

    #[test]
    fn reads_the_shells_helpers() {
        let filter = parse_object(
            "{ a: ISODate('2024-01-01'), b: new Date('2024-01-01T10:30'), c: Date(1700000000000), \
             d: UUID('3b241101-e2bb-4255-8caf-4136c566a962'), e: Timestamp(1700000000, 1), \
             f: MinKey, g: NumberInt('5'), h: NumberLong(9007199254740993), i: BinData(0, 'aGk='), \
             j: RegExp('^x', 'mi'), k: -Infinity, l: undefined, m: ObjectId() }",
        )
        .unwrap();
        assert_eq!(
            filter.get_datetime("a").unwrap().timestamp_millis(),
            1704067200000
        );
        assert_eq!(
            filter.get_datetime("b").unwrap().timestamp_millis(),
            1704105000000
        );
        assert_eq!(
            filter.get_datetime("c").unwrap().timestamp_millis(),
            1700000000000
        );
        assert!(matches!(filter.get("d"), Some(Bson::Binary(b)) if b.bytes.len() == 16));
        assert!(
            matches!(filter.get("e"), Some(Bson::Timestamp(t)) if t.time == 1700000000 && t.increment == 1)
        );
        assert!(matches!(filter.get("f"), Some(Bson::MinKey)));
        assert_eq!(filter.get_i32("g").unwrap(), 5);
        assert_eq!(filter.get_i64("h").unwrap(), 9007199254740993);
        assert!(matches!(filter.get("i"), Some(Bson::Binary(b)) if b.bytes == b"hi"));
        assert!(matches!(filter.get("j"), Some(Bson::RegularExpression(r)) if r.options == "im"));
        assert_eq!(filter.get_f64("k").unwrap(), f64::NEG_INFINITY);
        assert!(matches!(filter.get("l"), Some(Bson::Null)));
        assert!(filter.get_object_id("m").is_ok());
    }

    #[test]
    fn reads_complex_filters() {
        let query = parse_shell_query(
            "db.getCollection('orders').find({
                $or: [
                    { status: { $in: ['paid', 'shipped'] }, total: { $gte: 100, $lt: 500.5 } },
                    { items: { $elemMatch: { product: 'Laptop', qty: { $gt: 2 } } } },
                ],
                customer.loyalty.tier: { $ne: 'bronze' },
                tags: { $all: ['vip', 'express'] },
                discount: { $exists: true, $not: { $type: 'null' } },
                $expr: { $gt: ['$total', { $multiply: ['$shipping.cost', 10] }] },
            }, { _id: 0, orderNumber: 1, 'customer.email': 1 })
            .sort({ createdAt: -1, total: 1 }).skip(20).limit(-10)
            .hint({ status: 1, createdAt: -1 }).collation({ locale: 'es', strength: 1 }).maxTimeMS(5000);",
        )
        .unwrap();
        assert_eq!(query.kind, ShellKind::Find);
        assert_eq!(query.filter.get_array("$or").unwrap().len(), 2);
        assert!(query.filter.contains_key("customer.loyalty.tier"));
        assert!(query.filter.contains_key("$expr"));
        assert_eq!(query.projection.unwrap().get_i32("orderNumber").unwrap(), 1);
        assert_eq!(query.sort.unwrap().keys().count(), 2);
        assert_eq!((query.skip, query.limit), (Some(20), Some(10)));
        assert!(matches!(query.hint, Some(Bson::Document(_))));
        assert_eq!(query.collation.unwrap().get_str("locale").unwrap(), "es");
        assert_eq!(query.max_time_ms, Some(5000));
    }

    #[test]
    fn reads_every_operation() {
        let kind = |text: &str| parse_shell_query(text).unwrap().kind;
        assert_eq!(
            kind("db.orders.findOne({ status: 'paid' })"),
            ShellKind::FindOne
        );
        assert_eq!(
            kind("db.orders.find({ status: 'paid' }).count()"),
            ShellKind::Count
        );
        assert_eq!(
            kind("db.orders.countDocuments({ gift: true })"),
            ShellKind::Count
        );
        assert_eq!(kind("db.orders.count()"), ShellKind::Count);
        assert_eq!(kind("db.orders.estimatedDocumentCount()"), ShellKind::Count);
        assert_eq!(
            kind("db.orders.distinct('currency', { status: 'paid' })"),
            ShellKind::Distinct("currency".to_owned())
        );
        let ShellKind::Aggregate(stages) = kind(
            "db.getCollection('orders').aggregate([
                { $match: { status: 'delivered', createdAt: { $gte: ISODate('2024-01-01') } } },
                { $unwind: '$items' },
                { $group: { _id: '$items.product', revenue: { $sum: '$items.subtotal' }, n: { $sum: 1 } } },
                { $sort: { revenue: -1 } },
                { $project: { product: '$_id', revenue: { $round: ['$revenue', 2] }, n: 1, _id: 0 } },
            ], { allowDiskUse: true })",
        ) else {
            panic!("not a pipeline");
        };
        assert_eq!(stages.len(), 5);
        assert!(
            matches!(kind("[{ $sample: { size: 5 } }]"), ShellKind::Aggregate(s) if s.len() == 1)
        );
        let hinted = parse_shell_query("db.orders.find({}).hint('status_1_createdAt_-1')").unwrap();
        assert_eq!(
            hinted.hint,
            Some(Bson::String("status_1_createdAt_-1".to_owned()))
        );
    }

    #[test]
    fn ignores_calls_inside_strings() {
        let query = parse_shell_query("db.orders.find({ notes: 'call .sort( later' })").unwrap();
        assert!(query.sort.is_none());
        assert_eq!(query.filter.get_str("notes").unwrap(), "call .sort( later");
    }

    #[test]
    fn rejects_what_it_cannot_read() {
        assert!(parse_shell_query("db.orders.find({ a: foo })").is_err());
        assert!(parse_shell_query("db.orders.find({ a: /open })").is_err());
        assert!(parse_shell_query("db.orders.drop()").is_err());
    }

    #[test]
    fn builds_a_blank_template_from_the_richest_document() {
        let small = parse_object("{ _id: 1, name: 'a' }").unwrap();
        let rich = parse_object(
            "{ _id: 2, name: 'b', age: 30, address: { city: 'Lima', zip: '1' }, \
             items: [{ sku: 'x', qty: 2 }], tags: ['t'] }",
        )
        .unwrap();
        let (template, required) = blank_template(&[small, rich]).unwrap();
        assert!(!template.contains_key("_id"));
        assert_eq!(template.get_str("name").unwrap(), "");
        assert!(matches!(template.get("age"), Some(Bson::Null)));
        assert_eq!(
            template
                .get_document("address")
                .unwrap()
                .get_str("city")
                .unwrap(),
            ""
        );
        assert_eq!(template.get_array("items").unwrap().len(), 1);
        assert!(template.get_array("tags").unwrap().is_empty());
        assert_eq!(
            required,
            vec![
                "name",
                "age",
                "address.city",
                "address.zip",
                "items",
                "tags"
            ]
        );
        // The untouched template leaves every field unfilled.
        for path in &required {
            let path: Vec<String> = path.split('.').map(str::to_owned).collect();
            assert!(unfilled(value_at(&template, &path)), "{path:?}");
        }
    }

    #[test]
    fn finds_where_each_key_sits() {
        let text = shell_value(&Bson::Document(
            parse_object("{ name: '', address: { city: '' }, items: [{ sku: '' }] }").unwrap(),
        ));
        let positions = key_positions(&text);
        let line = |path: &str| {
            let (from, to) = positions[path];
            text[from..to].to_owned()
        };
        assert!(line("name").starts_with("\"name\""));
        assert!(line("address.city").starts_with("\"city\""));
        assert!(positions.contains_key("items"));
        assert!(!positions.contains_key("items.sku"));
    }

    #[test]
    fn reads_the_collection_a_shell_line_names() {
        let name = |text: &str| shell_collection(text);
        assert_eq!(
            name("db.getCollection('orders').find({})").as_deref(),
            Some("orders")
        );
        assert_eq!(
            name(" db . getCollection ( \"a.b\" ).find()").as_deref(),
            Some("a.b")
        );
        assert_eq!(
            name("db.getCollection('it\\'s').find()").as_deref(),
            Some("it's")
        );
        assert_eq!(name("db['users'].find()").as_deref(), Some("users"));
        assert_eq!(name("db.users.find({ a: 1 })").as_deref(), Some("users"));
        assert_eq!(
            name("// last week\ndb.logs.count()").as_deref(),
            Some("logs")
        );
        assert_eq!(name("{ a: 1 }"), None);
        assert_eq!(name("[]"), None);
        assert_eq!(name("db.getCollection('').find()"), None);
        assert_eq!(name("db.getCollection('x"), None);
        assert_eq!(name("db.runCommand({ ping: 1 })"), None);
        assert_eq!(name("dbx.find()"), None);
    }

    #[test]
    fn puts_a_filter_into_the_shell_line() {
        assert_eq!(
            with_filter(
                "db.getCollection('orders').find({}, { a: 1 }).sort({ b: -1 })",
                "{ \"status\" : \"paid\" }",
                "orders"
            ),
            "db.getCollection('orders').find({ \"status\" : \"paid\" }, { a: 1 }).sort({ b: -1 })"
        );
        assert_eq!(
            with_filter("db.getCollection('orders').find()", "{ a: 1 }", "orders"),
            "db.getCollection('orders').find({ a: 1 })"
        );
        assert_eq!(
            with_filter("db.orders.aggregate([])", "{ a: 1 }", "orders"),
            "db.getCollection('orders').find({ a: 1 })"
        );
        let filter = parse_object("{ total: { $gt: 1, $lt: 5 }, 'a.b': 'x' }").unwrap();
        let text = compact_shell(&Bson::Document(filter.clone()));
        assert!(!text.contains('\n'));
        assert_eq!(parse_object(&text).unwrap(), filter);
        assert_eq!(
            filter_path(&["items".into(), "0".into(), "sku".into()]),
            "items.sku"
        );
        assert_eq!(literal_regex("a.b(c)"), "a\\.b\\(c\\)");
    }
}
