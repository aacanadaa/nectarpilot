//! Reactive path-addressed JSON store with dot/bracket path grammar,
//! wildcard subscriptions, rollback, and operation preload logs.

use crate::error::CoreError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// Root namespaces exposed by the reactive store.
pub const ROOT_NAMES: &[&str] = &[
    "settings",
    "state",
    "accounts",
    "planters",
    "statistics",
    "analytics",
    "pathtest",
];

/// Maximum accepted number of segments in a single path.
pub const MAX_PATH_SEGMENTS: usize = 64;

/// A compiled path segment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathSegment {
    /// Dot-addressed object field (e.g. `settings.capture`).
    Field(String),
    /// Bracket-addressed object key (e.g. `settings.presets[Default]`).
    Key(String),
    /// Bracket-addressed array index (e.g. `accounts.accounts[0]`).
    Index(usize),
    /// Single-segment wildcard (`*` or `[*]`), used by listener patterns.
    Wildcard,
    /// Multi-segment wildcard (`**`), matches zero or more segments.
    GlobStar,
}

impl PathSegment {
    /// Returns true for `*` and `**`.
    pub fn is_wildcard(&self) -> bool {
        matches!(self, PathSegment::Wildcard | PathSegment::GlobStar)
    }
}

/// Operation kind recorded in `PathOp`/`PathChange`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PathOpKind {
    #[default]
    Set,
    Append,
    Delete,
    Rollback,
}

/// Wire/audit operation emitted by the store (safe to serialize to the UI).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathOp {
    pub op: PathOpKind,
    pub path: String,
    #[serde(default)]
    pub value: Option<Value>,
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

impl PathOp {
    /// Construct a new operation record.
    pub fn new(
        op: PathOpKind,
        path: impl Into<String>,
        value: Option<Value>,
        id: u64,
        client_id: Option<String>,
    ) -> Self {
        Self {
            op,
            path: path.into(),
            value,
            id,
            client_id,
        }
    }
}

/// Result of a store mutation. `previous` holds the full value at the path
/// before the operation so the change can be rolled back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathChange {
    pub path: String,
    #[serde(default)]
    pub op: PathOpKind,
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub previous: Option<Value>,
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

impl PathChange {
    /// Whether the path existed before this change.
    pub fn had_previous(&self) -> bool {
        self.previous.is_some()
    }
}

/// Opaque identifier for a listener subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SubscriptionId(pub u64);

fn validation(message: impl Into<String>) -> CoreError {
    CoreError::Validation(message.into())
}

/// Parse a concrete or wildcard path into compiled segments.
///
/// Grammar:
/// - dot-separated fields: `settings.gather.ai.hive_color`
/// - bracket keys: `settings.presets[Default].gather`
/// - array indices: `accounts.accounts[0].preset`
/// - quoted bracket keys: `settings.presets['My Preset']`
/// - wildcards: `*`/`[*]` (single segment) and `**` (zero or more segments)
///
/// The first segment must be one of [`ROOT_NAMES`].
pub fn parse_path(path: &str) -> Result<Vec<PathSegment>, CoreError> {
    if path.is_empty() {
        return Err(validation("path must not be empty"));
    }
    if path.trim() != path {
        return Err(validation(format!(
            "path must not have leading or trailing whitespace: {path:?}"
        )));
    }
    let bytes = path.as_bytes();
    let mut index = 0usize;
    let mut segments = Vec::new();

    // First token must be a dot-style field or wildcard.
    if bytes[0] == b'[' || bytes[0] == b'.' {
        return Err(validation(format!(
            "path must start with a root field name: {path:?}"
        )));
    }
    let (first, next) = parse_field_token(path, index)?;
    segments.push(first);
    index = next;

    while index < bytes.len() {
        match bytes[index] {
            b'.' => {
                index += 1;
                if index >= bytes.len() {
                    return Err(validation(format!("trailing '.' in path: {path:?}")));
                }
                if bytes[index] == b'.' {
                    return Err(validation(format!("empty path segment in: {path:?}")));
                }
                if bytes[index] == b'[' {
                    return Err(validation(format!(
                        "unexpected '[' after '.' in path: {path:?}"
                    )));
                }
                let (segment, next) = parse_field_token(path, index)?;
                segments.push(segment);
                index = next;
            }
            b'[' => {
                let (segment, next) = parse_bracket_token(path, index)?;
                segments.push(segment);
                index = next;
                if index < bytes.len() && bytes[index] != b'.' && bytes[index] != b'[' {
                    return Err(validation(format!(
                        "unexpected trailing characters after ']' in path: {path:?}"
                    )));
                }
            }
            _ => {
                return Err(validation(format!(
                    "unexpected character in path: {path:?}"
                )));
            }
        }
    }

    if segments.len() > MAX_PATH_SEGMENTS {
        return Err(validation(format!(
            "path has too many segments (max {MAX_PATH_SEGMENTS}): {path:?}"
        )));
    }

    match segments.first() {
        Some(PathSegment::Field(root)) if ROOT_NAMES.contains(&root.as_str()) => {}
        Some(PathSegment::Field(root)) => {
            return Err(validation(format!("unknown config root {root:?}")));
        }
        _ => {
            return Err(validation(format!(
                "path must start with a known root field: {path:?}"
            )));
        }
    }

    Ok(segments)
}

/// Alias for [`parse_path`] for callers that think in terms of compiling a
/// path into segments before use.
pub fn compile_path(path: &str) -> Result<Vec<PathSegment>, CoreError> {
    parse_path(path)
}

/// Reject paths containing wildcard segments (mutations require concrete
/// paths).
pub fn ensure_concrete(segments: &[PathSegment]) -> Result<(), CoreError> {
    if segments.iter().any(PathSegment::is_wildcard) {
        return Err(validation(
            "path must not contain wildcards for this operation",
        ));
    }
    Ok(())
}

/// Returns true when a compiled listener pattern matches a concrete path.
pub fn matches_segments(pattern: &[PathSegment], path: &[PathSegment]) -> bool {
    match_segments(pattern, path)
}

/// Parse and match a pattern against a concrete path string.
pub fn path_matches(pattern: &str, concrete_path: &str) -> Result<bool, CoreError> {
    let pattern = parse_path(pattern)?;
    let path = parse_path(concrete_path)?;
    ensure_concrete(&path)?;
    Ok(match_segments(&pattern, &path))
}

fn parse_field_token(path: &str, start: usize) -> Result<(PathSegment, usize), CoreError> {
    let bytes = path.as_bytes();
    let mut end = start;
    while end < bytes.len() && bytes[end] != b'.' && bytes[end] != b'[' {
        end += 1;
    }
    let token = &path[start..end];
    if token.is_empty() {
        return Err(validation(format!("empty path segment in: {path:?}")));
    }
    for ch in token.chars() {
        if ch.is_whitespace()
            || ch.is_control()
            || matches!(ch, '[' | ']' | '"' | '\'' | '\\' | ',' | '{' | '}')
        {
            return Err(validation(format!(
                "invalid character {ch:?} in path segment {token:?}"
            )));
        }
    }
    let segment = match token {
        "*" => PathSegment::Wildcard,
        "**" => PathSegment::GlobStar,
        other => PathSegment::Field(other.to_owned()),
    };
    Ok((segment, end))
}

fn parse_bracket_token(path: &str, start: usize) -> Result<(PathSegment, usize), CoreError> {
    let bytes = path.as_bytes();
    debug_assert_eq!(bytes[start], b'[');
    let mut pos = start + 1;
    if pos >= bytes.len() {
        return Err(validation(format!("unclosed '[' in path: {path:?}")));
    }
    if bytes[pos] == b']' {
        return Err(validation(format!(
            "empty bracket segment in path: {path:?}"
        )));
    }

    // Quoted key form: ['key'] or ["key"].
    if bytes[pos] == b'\'' || bytes[pos] == b'"' {
        let quote = bytes[pos];
        pos += 1;
        let mut key = String::new();
        let mut closed = false;
        while pos < bytes.len() {
            let ch = path[pos..].chars().next().unwrap_or('\0');
            if ch == '\\' {
                pos += 1;
                if pos >= bytes.len() {
                    return Err(validation(format!("unterminated escape in path: {path:?}")));
                }
                let escaped = path[pos..].chars().next().unwrap_or('\0');
                match escaped {
                    'n' => key.push('\n'),
                    't' => key.push('\t'),
                    other => key.push(other),
                }
                pos += escaped.len_utf8();
                continue;
            }
            if ch == quote as char {
                pos += 1;
                closed = true;
                break;
            }
            if ch.is_control() {
                return Err(validation(format!(
                    "control character in bracket key: {path:?}"
                )));
            }
            key.push(ch);
            pos += ch.len_utf8();
        }
        if !closed {
            return Err(validation(format!(
                "unterminated quoted bracket key in path: {path:?}"
            )));
        }
        if pos >= bytes.len() || bytes[pos] != b']' {
            return Err(validation(format!(
                "expected ']' after quoted bracket key in path: {path:?}"
            )));
        }
        if key.is_empty() {
            return Err(validation(format!("empty bracket key in path: {path:?}")));
        }
        return Ok((PathSegment::Key(key), pos + 1));
    }

    // Bare key / index / wildcard form.
    let mut end = pos;
    while end < bytes.len() && bytes[end] != b']' {
        if bytes[end] == b'[' {
            return Err(validation(format!(
                "nested '[' in bracket segment: {path:?}"
            )));
        }
        end += 1;
    }
    if end >= bytes.len() {
        return Err(validation(format!("unclosed '[' in path: {path:?}")));
    }
    let content = &path[pos..end];
    if content.is_empty() {
        return Err(validation(format!(
            "empty bracket segment in path: {path:?}"
        )));
    }
    if content
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(validation(format!(
            "whitespace is not allowed in bracket segment {content:?}"
        )));
    }
    if content == "*" {
        return Ok((PathSegment::Wildcard, end + 1));
    }
    if content == "**" {
        return Ok((PathSegment::GlobStar, end + 1));
    }
    if content.starts_with('-') || content.starts_with('+') {
        return Err(validation(format!(
            "invalid numeric bracket index {content:?}"
        )));
    }
    if content.bytes().all(|b| b.is_ascii_digit()) {
        let index = content.parse::<usize>().map_err(|_| {
            validation(format!(
                "array index out of range in bracket segment {content:?}"
            ))
        })?;
        return Ok((PathSegment::Index(index), end + 1));
    }
    if content.contains('.') || content.contains('"') || content.contains('\'') {
        return Err(validation(format!(
            "invalid bare bracket key {content:?} (quote it)"
        )));
    }
    Ok((PathSegment::Key(content.to_owned()), end + 1))
}

fn root_name(segments: &[PathSegment]) -> Result<&str, CoreError> {
    match segments.first() {
        Some(PathSegment::Field(name)) if ROOT_NAMES.contains(&name.as_str()) => Ok(name),
        Some(PathSegment::Field(name)) => Err(validation(format!("unknown config root {name:?}"))),
        _ => Err(validation("path must start with a known root field")),
    }
}

fn resolve<'a>(roots: &'a Map<String, Value>, segments: &[PathSegment]) -> Option<&'a Value> {
    let root = root_name(segments).ok()?;
    let mut current = roots.get(root)?;
    for segment in &segments[1..] {
        current = match segment {
            PathSegment::Field(name) | PathSegment::Key(name) => current.as_object()?.get(name)?,
            PathSegment::Index(index) => current.as_array()?.get(*index)?,
            PathSegment::Wildcard | PathSegment::GlobStar => return None,
        };
    }
    Some(current)
}

fn set_in_value(
    current: &mut Value,
    segments: &[PathSegment],
    value: Value,
) -> Result<(), CoreError> {
    if segments.is_empty() {
        *current = value;
        return Ok(());
    }
    match &segments[0] {
        PathSegment::Field(key) | PathSegment::Key(key) => {
            if current.is_null() {
                *current = Value::Object(Map::new());
            }
            let map = current.as_object_mut().ok_or_else(|| {
                validation(format!(
                    "cannot traverse field {key:?}: value is not an object"
                ))
            })?;
            if segments.len() == 1 {
                map.insert(key.clone(), value);
                Ok(())
            } else {
                let child = map
                    .entry(key.clone())
                    .or_insert_with(|| Value::Object(Map::new()));
                if child.is_null() {
                    *child = Value::Object(Map::new());
                }
                set_in_value(child, &segments[1..], value)
            }
        }
        PathSegment::Index(index) => {
            let array = current
                .as_array_mut()
                .ok_or_else(|| validation("cannot index a non-array value"))?;
            let len = array.len();
            if *index >= len {
                return Err(validation(format!(
                    "array index {index} out of bounds (len {len})"
                )));
            }
            set_in_value(&mut array[*index], &segments[1..], value)
        }
        PathSegment::Wildcard | PathSegment::GlobStar => Err(validation(
            "path must not contain wildcards for this operation",
        )),
    }
}

fn append_in_value(
    current: &mut Value,
    segments: &[PathSegment],
    value: Value,
) -> Result<(), CoreError> {
    if segments.is_empty() {
        return Err(validation("cannot append without a target path"));
    }
    match &segments[0] {
        PathSegment::Field(key) | PathSegment::Key(key) => {
            if current.is_null() {
                *current = Value::Object(Map::new());
            }
            let map = current.as_object_mut().ok_or_else(|| {
                validation(format!(
                    "cannot traverse field {key:?}: value is not an object"
                ))
            })?;
            if segments.len() == 1 {
                match map.get_mut(key) {
                    Some(Value::Array(array)) => {
                        array.push(value);
                        Ok(())
                    }
                    Some(_) => Err(validation(format!("append target {key:?} is not an array"))),
                    None => {
                        map.insert(key.clone(), Value::Array(vec![value]));
                        Ok(())
                    }
                }
            } else {
                let child = map
                    .entry(key.clone())
                    .or_insert_with(|| Value::Object(Map::new()));
                if child.is_null() {
                    *child = Value::Object(Map::new());
                }
                append_in_value(child, &segments[1..], value)
            }
        }
        PathSegment::Index(index) => {
            let array = current
                .as_array_mut()
                .ok_or_else(|| validation("cannot index a non-array value"))?;
            let len = array.len();
            if *index >= len {
                return Err(validation(format!(
                    "array index {index} out of bounds (len {len})"
                )));
            }
            append_in_value(&mut array[*index], &segments[1..], value)
        }
        PathSegment::Wildcard | PathSegment::GlobStar => Err(validation(
            "path must not contain wildcards for this operation",
        )),
    }
}

/// Delete a concrete path. Returns `Ok(None)` when the path does not exist.
fn delete_in_value(
    current: &mut Value,
    segments: &[PathSegment],
) -> Result<Option<Value>, CoreError> {
    if segments.is_empty() {
        return Err(validation("cannot delete an empty path"));
    }
    match &segments[0] {
        PathSegment::Field(key) | PathSegment::Key(key) => {
            let Some(map) = current.as_object_mut() else {
                return Ok(None);
            };
            if segments.len() == 1 {
                Ok(map.remove(key))
            } else {
                match map.get_mut(key) {
                    Some(child) => delete_in_value(child, &segments[1..]),
                    None => Ok(None),
                }
            }
        }
        PathSegment::Index(index) => {
            let Some(array) = current.as_array_mut() else {
                return Ok(None);
            };
            if *index >= array.len() {
                return Ok(None);
            }
            if segments.len() == 1 {
                Ok(Some(array.remove(*index)))
            } else {
                delete_in_value(&mut array[*index], &segments[1..])
            }
        }
        PathSegment::Wildcard | PathSegment::GlobStar => Err(validation(
            "path must not contain wildcards for this operation",
        )),
    }
}

fn segment_matches(pattern: &PathSegment, actual: &PathSegment) -> bool {
    match pattern {
        PathSegment::Wildcard | PathSegment::GlobStar => !actual.is_wildcard(),
        PathSegment::Field(a) | PathSegment::Key(a) => match actual {
            PathSegment::Field(b) | PathSegment::Key(b) => a == b,
            _ => false,
        },
        PathSegment::Index(a) => matches!(actual, PathSegment::Index(b) if a == b),
    }
}

fn match_segments(pattern: &[PathSegment], path: &[PathSegment]) -> bool {
    let Some((first, rest)) = pattern.split_first() else {
        return path.is_empty();
    };
    match first {
        PathSegment::GlobStar => {
            if match_segments(rest, path) {
                return true;
            }
            if let Some((_, path_rest)) = path.split_first() {
                return match_segments(pattern, path_rest);
            }
            false
        }
        other => {
            let Some((actual, path_rest)) = path.split_first() else {
                return false;
            };
            segment_matches(other, actual) && match_segments(rest, path_rest)
        }
    }
}

type Listener = Box<dyn Fn(&PathChange) + Send + Sync>;

struct Subscription {
    pattern: Vec<PathSegment>,
    callback: Listener,
}

/// Thread-unsafe store intended to be owned behind a mutex or in one actor.
pub struct PathStore {
    roots: Map<String, Value>,
    counter: u64,
    next_subscription: u64,
    preload: Vec<PathOp>,
    subscriptions: BTreeMap<SubscriptionId, Subscription>,
}

impl Default for PathStore {
    fn default() -> Self {
        Self::new()
    }
}

impl PathStore {
    /// Create a fresh store with every root namespace present as an empty
    /// JSON object and a zero operation counter.
    pub fn new() -> Self {
        let mut roots = Map::new();
        for name in ROOT_NAMES {
            roots.insert((*name).to_owned(), Value::Object(Map::new()));
        }
        Self {
            roots,
            counter: 0,
            next_subscription: 0,
            preload: Vec::new(),
            subscriptions: BTreeMap::new(),
        }
    }

    /// Replace a root namespace value, recording the operation in the preload
    /// log. Rejects unknown roots.
    pub fn with_root(&mut self, name: &str, value: Value) -> Result<(), CoreError> {
        if !ROOT_NAMES.contains(&name) {
            return Err(validation(format!("unknown config root {name:?}")));
        }
        let previous = self.roots.get(name).cloned();
        self.roots.insert(name.to_owned(), value.clone());
        let id = self.next_id();
        let segments = [PathSegment::Field(name.to_owned())];
        let change = PathChange {
            path: name.to_owned(),
            op: PathOpKind::Set,
            value: Some(value.clone()),
            previous,
            id,
            client_id: None,
        };
        self.record_op(PathOp::new(PathOpKind::Set, name, Some(value), id, None));
        self.notify(&segments, &change);
        Ok(())
    }

    /// Current operation counter (also the id of the most recent mutation).
    pub fn counter(&self) -> u64 {
        self.counter
    }

    /// All operations applied since the store was created (for client
    /// preload/bootstrap).
    pub fn preload_ops(&self) -> Vec<PathOp> {
        self.preload.clone()
    }

    /// Read a concrete path. Returns `None` for missing or malformed paths.
    pub fn get_path(&self, path: &str) -> Option<Value> {
        let segments = parse_path(path).ok()?;
        ensure_concrete(&segments).ok()?;
        resolve(&self.roots, &segments).cloned()
    }

    /// Set a concrete path, creating intermediate objects as needed.
    pub fn set_path(&mut self, path: &str, value: Value) -> Result<PathChange, CoreError> {
        self.set_path_with_client(path, value, None)
    }

    /// Set a concrete path and tag the change with a client id.
    pub fn set_path_with_client(
        &mut self,
        path: &str,
        value: Value,
        client_id: Option<String>,
    ) -> Result<PathChange, CoreError> {
        let segments = parse_path(path)?;
        ensure_concrete(&segments)?;
        let root = root_name(&segments)?.to_owned();
        let previous = resolve(&self.roots, &segments).cloned();
        if segments.len() == 1 {
            self.roots.insert(root, value.clone());
        } else {
            let root_value = self
                .roots
                .entry(root)
                .or_insert_with(|| Value::Object(Map::new()));
            if root_value.is_null() {
                *root_value = Value::Object(Map::new());
            }
            set_in_value(root_value, &segments[1..], value.clone())?;
        }
        let id = self.next_id();
        let change = PathChange {
            path: path.to_owned(),
            op: PathOpKind::Set,
            value: Some(value.clone()),
            previous,
            id,
            client_id: client_id.clone(),
        };
        self.record_op(PathOp::new(
            PathOpKind::Set,
            path,
            Some(value),
            id,
            client_id,
        ));
        self.notify(&segments, &change);
        Ok(change)
    }

    /// Append a value to the array at `path` (creating the array when the path
    /// is missing). Fails if the existing value is not an array.
    pub fn append_path(&mut self, path: &str, value: Value) -> Result<PathChange, CoreError> {
        self.append_path_with_client(path, value, None)
    }

    /// Append a value and tag the change with a client id.
    pub fn append_path_with_client(
        &mut self,
        path: &str,
        value: Value,
        client_id: Option<String>,
    ) -> Result<PathChange, CoreError> {
        let segments = parse_path(path)?;
        ensure_concrete(&segments)?;
        let root = root_name(&segments)?.to_owned();
        let previous = resolve(&self.roots, &segments).cloned();
        if segments.len() == 1 {
            match self.roots.get_mut(&root) {
                Some(Value::Array(array)) => array.push(value.clone()),
                Some(_) => {
                    return Err(validation(format!(
                        "append target {path:?} is not an array"
                    )))
                }
                None => {
                    self.roots.insert(root, Value::Array(vec![value.clone()]));
                }
            }
        } else {
            let root_value = self
                .roots
                .entry(root)
                .or_insert_with(|| Value::Object(Map::new()));
            if root_value.is_null() {
                *root_value = Value::Object(Map::new());
            }
            append_in_value(root_value, &segments[1..], value.clone())?;
        }
        let id = self.next_id();
        let change = PathChange {
            path: path.to_owned(),
            op: PathOpKind::Append,
            value: Some(value.clone()),
            previous,
            id,
            client_id: client_id.clone(),
        };
        self.record_op(PathOp::new(
            PathOpKind::Append,
            path,
            Some(value),
            id,
            client_id,
        ));
        self.notify(&segments, &change);
        Ok(change)
    }

    /// Delete a concrete path. Fails when the path does not exist.
    pub fn delete_path(&mut self, path: &str) -> Result<PathChange, CoreError> {
        self.delete_path_with_client(path, None)
    }

    /// Delete a concrete path and tag the change with a client id.
    pub fn delete_path_with_client(
        &mut self,
        path: &str,
        client_id: Option<String>,
    ) -> Result<PathChange, CoreError> {
        let segments = parse_path(path)?;
        ensure_concrete(&segments)?;
        let root = root_name(&segments)?.to_owned();
        let previous = if segments.len() == 1 {
            self.roots.remove(&root)
        } else {
            match self.roots.get_mut(&root) {
                Some(root_value) => delete_in_value(root_value, &segments[1..])?,
                None => None,
            }
        };
        let Some(previous) = previous else {
            return Err(validation(format!("path not found: {path:?}")));
        };
        let id = self.next_id();
        let change = PathChange {
            path: path.to_owned(),
            op: PathOpKind::Delete,
            value: None,
            previous: Some(previous),
            id,
            client_id: client_id.clone(),
        };
        self.record_op(PathOp::new(PathOpKind::Delete, path, None, id, client_id));
        self.notify(&segments, &change);
        Ok(change)
    }

    /// Restore the value at `change.path` to `change.previous` (or delete the
    /// path when there was no previous value).
    pub fn rollback(&mut self, change: &PathChange) -> Result<(), CoreError> {
        let segments = parse_path(&change.path)?;
        ensure_concrete(&segments)?;
        let root = root_name(&segments)?.to_owned();
        let current = resolve(&self.roots, &segments).cloned();
        let restored = change.previous.clone();
        match &restored {
            Some(value) => {
                if segments.len() == 1 {
                    self.roots.insert(root, value.clone());
                } else {
                    let root_value = self
                        .roots
                        .entry(root)
                        .or_insert_with(|| Value::Object(Map::new()));
                    if root_value.is_null() {
                        *root_value = Value::Object(Map::new());
                    }
                    set_in_value(root_value, &segments[1..], value.clone())?;
                }
            }
            None => {
                if segments.len() == 1 {
                    self.roots.remove(&root);
                } else if let Some(root_value) = self.roots.get_mut(&root) {
                    let _ = delete_in_value(root_value, &segments[1..])?;
                }
            }
        }
        let id = self.next_id();
        let rollback_change = PathChange {
            path: change.path.clone(),
            op: PathOpKind::Rollback,
            value: restored.clone(),
            previous: current,
            id,
            client_id: change.client_id.clone(),
        };
        self.record_op(PathOp::new(
            PathOpKind::Rollback,
            &change.path,
            restored,
            id,
            change.client_id.clone(),
        ));
        self.notify(&segments, &rollback_change);
        Ok(())
    }

    /// Snapshot one root namespace.
    pub fn snapshot_root(&self, name: &str) -> Option<Value> {
        self.roots.get(name).cloned()
    }

    /// Snapshot all root namespaces.
    pub fn snapshot_all(&self) -> Map<String, Value> {
        self.roots.clone()
    }

    /// Subscribe to a concrete path or a `*` / `**` wildcard pattern.
    ///
    /// Malformed patterns are accepted as a no-op subscription that never
    /// fires; use [`PathStore::try_subscribe`] when validation errors are
    /// needed.
    pub fn subscribe<F>(&mut self, pattern: &str, callback: F) -> SubscriptionId
    where
        F: Fn(&PathChange) + Send + Sync + 'static,
    {
        let pattern = parse_path(pattern).unwrap_or_default();
        self.insert_subscription(pattern, callback)
    }

    /// Subscribe to a concrete path or wildcard pattern, rejecting malformed
    /// patterns with [`CoreError::Validation`].
    pub fn try_subscribe<F>(
        &mut self,
        pattern: &str,
        callback: F,
    ) -> Result<SubscriptionId, CoreError>
    where
        F: Fn(&PathChange) + Send + Sync + 'static,
    {
        let pattern = parse_path(pattern)?;
        Ok(self.insert_subscription(pattern, callback))
    }

    fn insert_subscription<F>(&mut self, pattern: Vec<PathSegment>, callback: F) -> SubscriptionId
    where
        F: Fn(&PathChange) + Send + Sync + 'static,
    {
        self.next_subscription += 1;
        let id = SubscriptionId(self.next_subscription);
        self.subscriptions.insert(
            id,
            Subscription {
                pattern,
                callback: Box::new(callback),
            },
        );
        id
    }

    /// Remove a listener. Returns true when the subscription existed.
    pub fn unsubscribe(&mut self, id: SubscriptionId) -> bool {
        self.subscriptions.remove(&id).is_some()
    }

    fn next_id(&mut self) -> u64 {
        self.counter += 1;
        self.counter
    }

    fn record_op(&mut self, op: PathOp) {
        self.preload.push(op);
    }

    fn notify(&self, segments: &[PathSegment], change: &PathChange) {
        for subscription in self.subscriptions.values() {
            if match_segments(&subscription.pattern, segments) {
                (subscription.callback)(change);
            }
        }
    }
}

/// Thread-safe handle around [`PathStore`] for use across UI/engine/IPC
/// threads.
#[derive(Clone, Default)]
pub struct PathStoreHandle {
    inner: Arc<Mutex<PathStore>>,
}

impl PathStoreHandle {
    /// Wrap an existing store.
    pub fn new(store: PathStore) -> Self {
        Self {
            inner: Arc::new(Mutex::new(store)),
        }
    }

    /// Wrap a fresh default store.
    pub fn fresh() -> Self {
        Self::new(PathStore::new())
    }

    fn lock(&self) -> MutexGuard<'_, PathStore> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Counter of the underlying store.
    pub fn counter(&self) -> u64 {
        self.lock().counter()
    }

    /// Preload operations of the underlying store.
    pub fn preload_ops(&self) -> Vec<PathOp> {
        self.lock().preload_ops()
    }

    /// Read a concrete path.
    pub fn get_path(&self, path: &str) -> Option<Value> {
        self.lock().get_path(path)
    }

    /// Replace a root namespace.
    pub fn with_root(&self, name: &str, value: Value) -> Result<(), CoreError> {
        self.lock().with_root(name, value)
    }

    /// Set a concrete path.
    pub fn set_path(&self, path: &str, value: Value) -> Result<PathChange, CoreError> {
        self.lock().set_path(path, value)
    }

    /// Append to an array path.
    pub fn append_path(&self, path: &str, value: Value) -> Result<PathChange, CoreError> {
        self.lock().append_path(path, value)
    }

    /// Delete a concrete path.
    pub fn delete_path(&self, path: &str) -> Result<PathChange, CoreError> {
        self.lock().delete_path(path)
    }

    /// Roll back a previous change.
    pub fn rollback(&self, change: &PathChange) -> Result<(), CoreError> {
        self.lock().rollback(change)
    }

    /// Snapshot one root namespace.
    pub fn snapshot_root(&self, name: &str) -> Option<Value> {
        self.lock().snapshot_root(name)
    }

    /// Snapshot all root namespaces.
    pub fn snapshot_all(&self) -> Map<String, Value> {
        self.lock().snapshot_all()
    }

    /// Subscribe to a path pattern.
    pub fn subscribe<F>(&self, pattern: &str, callback: F) -> SubscriptionId
    where
        F: Fn(&PathChange) + Send + Sync + 'static,
    {
        self.lock().subscribe(pattern, callback)
    }

    /// Subscribe to a path pattern, rejecting malformed patterns.
    pub fn try_subscribe<F>(&self, pattern: &str, callback: F) -> Result<SubscriptionId, CoreError>
    where
        F: Fn(&PathChange) + Send + Sync + 'static,
    {
        self.lock().try_subscribe(pattern, callback)
    }

    /// Remove a listener.
    pub fn unsubscribe(&self, id: SubscriptionId) -> bool {
        self.lock().unsubscribe(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    fn segments(path: &str) -> Vec<PathSegment> {
        parse_path(path).unwrap()
    }

    #[test]
    fn root_names_are_canonical() {
        assert_eq!(
            ROOT_NAMES,
            &[
                "settings",
                "state",
                "accounts",
                "planters",
                "statistics",
                "analytics",
                "pathtest"
            ]
        );
        let store = PathStore::new();
        for root in ROOT_NAMES {
            assert_eq!(store.snapshot_root(root), Some(json!({})));
        }
    }

    #[test]
    fn parses_dot_bracket_quoted_index_and_wildcards() {
        assert_eq!(
            segments("settings.presets[Default].gather.ai.hive_color"),
            vec![
                PathSegment::Field("settings".into()),
                PathSegment::Field("presets".into()),
                PathSegment::Key("Default".into()),
                PathSegment::Field("gather".into()),
                PathSegment::Field("ai".into()),
                PathSegment::Field("hive_color".into()),
            ]
        );
        assert_eq!(
            segments("accounts.accounts[0].preset"),
            vec![
                PathSegment::Field("accounts".into()),
                PathSegment::Field("accounts".into()),
                PathSegment::Index(0),
                PathSegment::Field("preset".into()),
            ]
        );
        assert_eq!(
            segments("state.macros[acc1].networking.**"),
            vec![
                PathSegment::Field("state".into()),
                PathSegment::Field("macros".into()),
                PathSegment::Key("acc1".into()),
                PathSegment::Field("networking".into()),
                PathSegment::GlobStar,
            ]
        );
        assert_eq!(
            segments("settings.presets[*].discord.pings.*UserID"),
            vec![
                PathSegment::Field("settings".into()),
                PathSegment::Field("presets".into()),
                PathSegment::Wildcard,
                PathSegment::Field("discord".into()),
                PathSegment::Field("pings".into()),
                PathSegment::Field("*UserID".into()),
            ]
        );
        assert_eq!(
            segments("settings.presets['My Preset'].join"),
            vec![
                PathSegment::Field("settings".into()),
                PathSegment::Field("presets".into()),
                PathSegment::Key("My Preset".into()),
                PathSegment::Field("join".into()),
            ]
        );
        assert_eq!(
            segments("accounts.accounts[0][1]"),
            vec![
                PathSegment::Field("accounts".into()),
                PathSegment::Field("accounts".into()),
                PathSegment::Index(0),
                PathSegment::Index(1),
            ]
        );
        assert!(compile_path("state.macros[**].x").is_ok());
    }

    #[test]
    fn rejects_malformed_paths() {
        let bad = [
            "",
            " settings.x",
            "settings.x ",
            ".",
            "settings..x",
            "settings.x.",
            "settings.x[",
            "settings.x[]",
            "settings.x[abc",
            "settings.x[0]trailing",
            "settings.x[-1]",
            "settings.x[1.5]",
            "settings.x['unterminated]",
            "settings.x['a']b",
            "settings.x[0",
            "settings[0]x",
            "unknown_root.x",
            "[settings].x",
            "settings.x[99999999999999999999999999999999999999]",
        ];
        for path in bad {
            assert!(
                parse_path(path).is_err(),
                "expected malformed path to be rejected: {path:?}"
            );
        }
        let deep = format!("settings{}", ".a".repeat(MAX_PATH_SEGMENTS + 1));
        assert!(parse_path(&deep).is_err());
    }

    #[test]
    fn set_get_append_delete_and_nested_creation() {
        let mut store = PathStore::new();
        let change = store
            .set_path(
                "settings.presets[Default].gather.ai.hive_color",
                json!("blue"),
            )
            .unwrap();
        assert_eq!(change.previous, None);
        assert_eq!(change.op, PathOpKind::Set);
        assert_eq!(change.id, 1);
        assert_eq!(store.counter(), 1);
        assert_eq!(
            store.get_path("settings.presets[Default].gather.ai.hive_color"),
            Some(json!("blue"))
        );
        assert_eq!(
            store.get_path("settings.presets[Default]"),
            Some(json!({"gather": {"ai": {"hive_color": "blue"}}}))
        );

        let append = store
            .append_path(
                "accounts.accounts",
                json!({"name": "Main", "preset": "Default"}),
            )
            .unwrap();
        assert_eq!(append.op, PathOpKind::Append);
        assert_eq!(append.previous, None);
        store
            .append_path(
                "accounts.accounts",
                json!({"name": "Alt", "preset": "Blue"}),
            )
            .unwrap();
        assert_eq!(
            store.get_path("accounts.accounts[1].name"),
            Some(json!("Alt"))
        );
        let indexed = store
            .set_path("accounts.accounts[0].preset", json!("Mixed"))
            .unwrap();
        assert_eq!(indexed.previous, Some(json!("Default")));
        assert_eq!(
            store.get_path("accounts.accounts[0].preset"),
            Some(json!("Mixed"))
        );

        assert!(store.set_path("settings.*.bad", json!(1)).is_err());
        assert!(store
            .set_path("accounts.accounts[9].preset", json!("x"))
            .is_err());
        store
            .set_path("settings.capture", json!({"backend": "auto"}))
            .unwrap();
        assert!(store.append_path("settings.capture", json!(1)).is_err());

        let deleted = store.delete_path("accounts.accounts[0]").unwrap();
        assert_eq!(deleted.previous.unwrap()["name"], json!("Main"));
        assert_eq!(
            store.get_path("accounts.accounts[0].name"),
            Some(json!("Alt"))
        );
        assert!(store.delete_path("accounts.accounts[10]").is_err());
        assert!(store.get_path("not a path").is_none());
    }

    #[test]
    fn rollback_restores_previous_values_and_deletes_new_paths() {
        let mut store = PathStore::new();
        store
            .set_path("state.config.activeAccount", json!("Main"))
            .unwrap();
        let change = store
            .set_path("state.config.activeAccount", json!("Alt"))
            .unwrap();
        assert_eq!(change.previous, Some(json!("Main")));
        store.rollback(&change).unwrap();
        assert_eq!(
            store.get_path("state.config.activeAccount"),
            Some(json!("Main"))
        );
        assert_eq!(store.counter(), 3);
        assert_eq!(store.preload_ops().last().unwrap().op, PathOpKind::Rollback);

        let created = store.set_path("state.foo.bar", json!(5)).unwrap();
        assert_eq!(created.previous, None);
        store.rollback(&created).unwrap();
        assert_eq!(store.get_path("state.foo.bar"), None);

        let appended = store
            .append_path("statistics.sessions", json!({"id": 1}))
            .unwrap();
        store
            .append_path("statistics.sessions", json!({"id": 2}))
            .unwrap();
        // The path did not exist before the append, so rollback removes it.
        store.rollback(&appended).unwrap();
        assert_eq!(store.get_path("statistics.sessions"), None);
        let created_array = store.set_path("statistics.sessions", json!([])).unwrap();
        store
            .append_path("statistics.sessions", json!({"id": 1}))
            .unwrap();
        store.rollback(&created_array).unwrap();
        assert_eq!(store.get_path("statistics.sessions"), None);

        // Rolling back a deletion restores the deleted value.
        let delete = store.delete_path("state.config.activeAccount").unwrap();
        assert_eq!(store.get_path("state.config.activeAccount"), None);
        store.rollback(&delete).unwrap();
        assert_eq!(
            store.get_path("state.config.activeAccount"),
            Some(json!("Main"))
        );
    }

    #[test]
    fn wildcard_listeners_dispatch_exact_single_and_globstar() {
        let mut store = PathStore::new();
        let events: Arc<Mutex<Vec<(String, String, PathOpKind)>>> =
            Arc::new(Mutex::new(Vec::new()));

        let sink = Arc::clone(&events);
        let exact = store.subscribe("settings.capture.dry_run", move |change| {
            sink.lock()
                .unwrap()
                .push(("exact".into(), change.path.clone(), change.op));
        });

        let sink = Arc::clone(&events);
        let single = store.subscribe("settings.presets[*].gather.ai.hive_color", move |change| {
            sink.lock()
                .unwrap()
                .push(("single".into(), change.path.clone(), change.op));
        });

        let sink = Arc::clone(&events);
        let glob = store.subscribe("state.macros[acc1].networking.**", move |change| {
            sink.lock()
                .unwrap()
                .push(("glob".into(), change.path.clone(), change.op));
        });

        let sink = Arc::clone(&events);
        let any_child = store.subscribe("state.macros.*.status", move |change| {
            sink.lock()
                .unwrap()
                .push(("any_status".into(), change.path.clone(), change.op));
        });

        store
            .set_path("settings.capture.dry_run", json!(false))
            .unwrap();
        store
            .set_path(
                "settings.presets[Default].gather.ai.hive_color",
                json!("red"),
            )
            .unwrap();
        store
            .set_path("settings.presets[Blue].gather.ai.hive_color", json!("blue"))
            .unwrap();
        store
            .set_path("state.macros[acc1].networking.unused.key", json!(1))
            .unwrap();
        store
            .set_path("state.macros[acc1].networking", json!({"role": "main"}))
            .unwrap();
        store
            .set_path("state.macros[acc1].status", json!("gathering"))
            .unwrap();
        store
            .set_path("state.macros[acc2].status", json!("idle"))
            .unwrap();
        store
            .set_path("state.macros[acc1].networking.other", json!(true))
            .unwrap();
        store
            .append_path(
                "state.macros[acc1].networking.savedRelays",
                json!({"name": "r"}),
            )
            .unwrap();

        let log = events.lock().unwrap().clone();
        let labels: Vec<&str> = log.iter().map(|(label, _, _)| label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "exact",
                "single",
                "single",
                "glob",
                "glob",
                "any_status",
                "any_status",
                "glob",
                "glob",
            ]
        );
        assert_eq!(log[0].1, "settings.capture.dry_run");
        assert_eq!(log[4].2, PathOpKind::Set);
        assert_eq!(log[8].2, PathOpKind::Append);

        assert!(store.unsubscribe(exact));
        assert!(!store.unsubscribe(exact));
        assert!(store.unsubscribe(single));
        assert!(store.unsubscribe(glob));
        assert!(store.unsubscribe(any_child));
        store
            .set_path("settings.capture.dry_run", json!(true))
            .unwrap();
        assert_eq!(events.lock().unwrap().len(), 9);
    }

    #[test]
    fn subscribe_rejects_malformed_patterns_and_root_ops_record_preload() {
        let mut store = PathStore::new();
        assert!(store.try_subscribe("bad..path", |_| {}).is_err());
        assert!(store.try_subscribe("nope.x", |_| {}).is_err());

        assert!(store.with_root("unknown", json!({})).is_err());
        store.with_root("pathtest", json!({"routes": []})).unwrap();
        assert_eq!(store.snapshot_root("pathtest"), Some(json!({"routes": []})));
        let ops = store.preload_ops();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].op, PathOpKind::Set);
        assert_eq!(ops[0].path, "pathtest");
        assert_eq!(ops[0].id, 1);
        let snapshot = store.snapshot_all();
        assert_eq!(snapshot.len(), ROOT_NAMES.len());

        // The infallible variant yields a no-op subscription.
        let id = store.subscribe("bad..path", |_| {});
        store
            .set_path("settings.capture.dry_run", json!(true))
            .unwrap();
        assert!(store.unsubscribe(id));
    }

    #[test]
    fn path_matching_handles_globstar_zero_or_more_and_field_key_equivalence() {
        assert!(path_matches(
            "state.macros[*].networking.**",
            "state.macros[a].networking"
        )
        .unwrap());
        assert!(path_matches(
            "state.macros[*].networking.**",
            "state.macros[a].networking.x.y"
        )
        .unwrap());
        assert!(!path_matches("state.macros[*].networking.**", "state.macros[a].other").unwrap());
        assert!(path_matches(
            "settings.presets.Default.gather",
            "settings.presets[Default].gather"
        )
        .unwrap());
        assert!(!path_matches("state.*", "state.a.b").unwrap());
        assert!(path_matches("state.**", "state.a.b.c").unwrap());
        assert!(!path_matches("state.a", "state.a.b").unwrap());
        assert!(
            path_matches("accounts.accounts[0].preset", "accounts.accounts[0].preset").unwrap()
        );
        assert!(
            !path_matches("accounts.accounts[0].preset", "accounts.accounts[1].preset").unwrap()
        );
    }

    #[test]
    fn path_ops_serialize_with_lowercase_op_names() {
        let op = PathOp::new(
            PathOpKind::Append,
            "statistics.sessions",
            Some(json!({"id": 1})),
            7,
            Some("ui-1".into()),
        );
        let value = serde_json::to_value(&op).unwrap();
        assert_eq!(value["op"], json!("append"));
        assert_eq!(value["path"], json!("statistics.sessions"));
        assert_eq!(value["id"], json!(7));
        assert_eq!(value["client_id"], json!("ui-1"));
        let round: PathOp = serde_json::from_value(json!({
            "op": "delete",
            "path": "state.foo",
            "value": null,
            "id": 9
        }))
        .unwrap();
        assert_eq!(round.op, PathOpKind::Delete);
        assert_eq!(round.client_id, None);
    }

    #[test]
    fn handle_is_thread_safe_and_shares_state() {
        let handle = PathStoreHandle::fresh();
        let clone = handle.clone();
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        handle.subscribe("state.**", move |change| {
            sink.lock().unwrap().push(change.path.clone());
        });
        let worker = std::thread::spawn(move || {
            clone
                .set_path("state.macros[Main].status", json!("gathering"))
                .unwrap();
        });
        worker.join().unwrap();
        assert_eq!(
            handle.get_path("state.macros[Main].status"),
            Some(json!("gathering"))
        );
        assert_eq!(handle.counter(), 1);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }
}
