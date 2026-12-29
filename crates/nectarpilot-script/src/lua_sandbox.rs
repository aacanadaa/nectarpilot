//! Sandboxed Lua 5.4 pattern engine.
//!
//! Patterns are ordinary Lua 5.4 scripts, but they execute in a deliberately
//! tiny environment: only the safe base helpers plus `table`, `math`, and a
//! `string` library with `string.dump` removed. The pattern API is exposed as
//! plain globals that append validated [`FlatStep`] values to a bounded step
//! list. There is no `os`, `io`, `package`, `debug`, `dofile`, `loadfile`,
//! `load`, `require`, `collectgarbage`, or `newproxy`.
//!
//! Four independent layers protect the host:
//! 1. A static token scan rejects obviously disallowed APIs before the Lua
//!    state is even created.
//! 2. The Lua environment is constructed from `StdLib::NONE` plus explicitly
//!    chosen libraries, then scrubbed of every unsafe base function.
//! 3. Runtime budgets enforce instructions, recursion depth, wall-clock time,
//!    memory, produced steps, and per-step sleeps.
//! 4. Every emitted step is re-validated in Rust before it is returned.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::{
    DebugEvent, Function, HookTriggers, Lua, LuaOptions, LuaSerdeExt, MultiValue, StdLib, Table,
    Value as LuaValue, VmState,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ScriptError;
use crate::plan::FlatStep;

/// Largest distance a single movement action may request, in studs.
pub const MAX_STUDS_PER_ACTION: f32 = 100_000.0;
/// Largest absolute camera pitch accepted by `SetPitch`, in degrees.
pub const MAX_PITCH_DEGREES: f32 = 90.0;
/// Maximum length of a `Status` message, matching the YAML plan validator.
pub const MAX_STATUS_CHARS: usize = 200;
/// Maximum length of a `SetName` pattern name.
pub const MAX_PATTERN_NAME_LEN: usize = 80;

const MAX_SOURCE_BYTES: usize = 256 * 1024;
const MAX_SETTINGS_BYTES: usize = 32 * 1024;
/// Hook trigger interval in VM instructions.
const HOOK_INSTRUCTION_INTERVAL: u32 = 500;
/// Maximum Lua call stack depth (roughly matching the documented 256 limit).
const MAX_CALL_DEPTH: usize = 256;
/// Sentinel error message used to unwind cleanly out of `Exit()`.
const EXIT_SENTINEL: &str = "__nectarpilot_pattern_exit__";

// ---------------------------------------------------------------------------
// Budget and metadata types
// ---------------------------------------------------------------------------

/// Hard resource limits applied to a single Lua pattern execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LuaBudget {
    /// Maximum approximate VM instructions before the hook aborts execution.
    pub max_instructions: u64,
    /// Maximum number of [`FlatStep`] values a pattern may emit.
    pub max_steps: u32,
    /// Maximum milliseconds accepted by `Sleep`, `SleepAlign`, or `KeyPress`.
    pub max_sleep_ms: u64,
    /// Maximum wall-clock time for script execution, in milliseconds.
    pub max_wall_ms: u64,
    /// Maximum Lua heap usage allocated by this state, in bytes.
    pub max_memory_bytes: usize,
}

impl Default for LuaBudget {
    fn default() -> Self {
        Self {
            max_instructions: 100_000,
            max_steps: 512,
            max_sleep_ms: 10_000,
            max_wall_ms: 2_000,
            max_memory_bytes: 8 * 1024 * 1024,
        }
    }
}

/// Metadata discovered while compiling/expanding a Lua pattern.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LuaPatternMetadata {
    /// Display name supplied via `SetName("...")`.
    pub name: String,
    /// Pattern length in studs (`SetLength`), default `0.0`.
    pub length: f32,
    /// Pattern width in studs (`SetWidth`), default `0.0`.
    pub width: f32,
    /// Pattern repetitions (`SetRepetitions`), default `1`.
    pub repetitions: u32,
    /// Pattern alignment (`SetAlignment`), default `0.0`.
    pub alignment: f32,
    /// Parsed `@Settings { ... }` JSON comment, if present.
    #[serde(default)]
    pub settings: Option<Value>,
    /// Source file path, set by the pattern library when loaded from disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<PathBuf>,
}

impl Default for LuaPatternMetadata {
    fn default() -> Self {
        Self {
            name: String::new(),
            length: 0.0,
            width: 0.0,
            repetitions: 1,
            alignment: 0.0,
            settings: None,
            source_path: None,
        }
    }
}

impl LuaPatternMetadata {
    /// Returns a copy of this metadata with `source_path` populated.
    pub fn with_source_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.source_path = Some(path.into());
        self
    }
}

/// Read-only runtime inputs visible to a Lua pattern.
///
/// `state` backs `QueryState(path)`, `settings` (merged over any `@Settings`
/// defaults) backs `QuerySetting(path)`, and the scalar fields seed the
/// read-only `Pattern.*` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LuaPatternContext {
    /// Read-only runtime state queried via `QueryState(path)`.
    pub state: BTreeMap<String, Value>,
    /// Read-only settings queried via `QuerySetting(path)`.
    pub settings: BTreeMap<String, Value>,
    /// Current iteration exposed as `Pattern.Iteration`.
    pub iteration: u32,
    /// Interrupt flag exposed as `Pattern.Interrupt`.
    pub interrupt: bool,
    /// Initial length exposed as `Pattern.Length`.
    pub length: f32,
    /// Initial width exposed as `Pattern.Width`.
    pub width: f32,
    /// Initial repetitions exposed as `Pattern.Repetitions`.
    pub repetitions: u32,
    /// Initial alignment exposed as `Pattern.Alignment`.
    pub alignment: f32,
}

impl Default for LuaPatternContext {
    fn default() -> Self {
        Self {
            state: BTreeMap::new(),
            settings: BTreeMap::new(),
            iteration: 0,
            interrupt: false,
            length: 0.0,
            width: 0.0,
            repetitions: 1,
            alignment: 0.0,
        }
    }
}

// ---------------------------------------------------------------------------
// Static admission check
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokenKind {
    Ident(String),
    Punct(char),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Token {
    kind: TokenKind,
    line: usize,
}

fn long_bracket_open(bytes: &[u8], pos: usize) -> Option<usize> {
    if bytes.get(pos) != Some(&b'[') {
        return None;
    }
    let mut cursor = pos + 1;
    let mut level = 0usize;
    while bytes.get(cursor) == Some(&b'=') {
        level += 1;
        cursor += 1;
    }
    if bytes.get(cursor) == Some(&b'[') {
        Some(level)
    } else {
        None
    }
}

fn skip_long_bracket(bytes: &[u8], mut pos: usize, level: usize, line: &mut usize) -> usize {
    while pos < bytes.len() {
        if bytes[pos] == b'\n' {
            *line += 1;
            pos += 1;
            continue;
        }
        if bytes[pos] == b']' {
            let mut cursor = pos + 1;
            let mut equals = 0usize;
            while equals < level && bytes.get(cursor) == Some(&b'=') {
                equals += 1;
                cursor += 1;
            }
            if equals == level && bytes.get(cursor) == Some(&b']') {
                return cursor + 1;
            }
        }
        pos += 1;
    }
    pos
}

/// Tokenize enough of Lua to strip comments and string literals safely.
///
/// The scanner only needs identifiers and punctuation, but it has to
/// understand long brackets (`[[...]]`, `[=[...]=]`) and quoted escapes so a
/// banned word inside a comment or a status string is not a false positive.
fn lex_tokens(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;

    while i < len {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\r' | 0x0b | 0x0c => i += 1,
            b'\n' => {
                line += 1;
                i += 1;
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                if let Some(level) = long_bracket_open(bytes, i + 2) {
                    let content_start = i + 2 + 1 + level + 1;
                    i = skip_long_bracket(bytes, content_start, level, &mut line);
                } else {
                    while i < len && bytes[i] != b'\n' {
                        i += 1;
                    }
                }
            }
            b'[' => {
                if let Some(level) = long_bracket_open(bytes, i) {
                    let content_start = i + 1 + level + 1;
                    i = skip_long_bracket(bytes, content_start, level, &mut line);
                } else {
                    tokens.push(Token {
                        kind: TokenKind::Punct('['),
                        line,
                    });
                    i += 1;
                }
            }
            b'"' | b'\'' => {
                let quote = b;
                i += 1;
                while i < len {
                    let c = bytes[i];
                    if c == b'\\' {
                        if bytes.get(i + 1) == Some(&b'\n') {
                            line += 1;
                        }
                        i = (i + 2).min(len);
                        continue;
                    }
                    if c == quote {
                        i += 1;
                        break;
                    }
                    if c == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = i;
                i += 1;
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let ident = String::from_utf8_lossy(&bytes[start..i]).into_owned();
                tokens.push(Token {
                    kind: TokenKind::Ident(ident),
                    line,
                });
            }
            b'0'..=b'9' => {
                // Skip numeric literals including hex, exponents, and decimals.
                i += 1;
                while i < len {
                    let c = bytes[i];
                    if c.is_ascii_alphanumeric() || c == b'_' {
                        i += 1;
                    } else if c == b'.' {
                        if bytes.get(i + 1) == Some(&b'.') {
                            break;
                        }
                        i += 1;
                    } else if (c == b'+' || c == b'-')
                        && i > 0
                        && matches!(bytes[i - 1], b'e' | b'E' | b'p' | b'P')
                    {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            _ => {
                if b.is_ascii() {
                    tokens.push(Token {
                        kind: TokenKind::Punct(b as char),
                        line,
                    });
                }
                i += 1;
            }
        }
    }

    tokens
}

fn disallowed_identifier_reason(ident: &str) -> Option<&'static str> {
    match ident {
        "os" => Some("the `os` library is unavailable in patterns"),
        "io" => Some("the `io` library is unavailable in patterns"),
        "package" => Some("the `package` library is unavailable in patterns"),
        "debug" => Some("the `debug` library is unavailable in patterns"),
        "loadlib" => Some("`loadlib` is not allowed in patterns"),
        "dofile" => Some("`dofile` is not allowed in patterns"),
        "loadfile" => Some("`loadfile` is not allowed in patterns"),
        "load" | "loadstring" => Some("dynamic code loading is not allowed in patterns"),
        "require" => Some("`require` is not allowed in patterns"),
        "collectgarbage" => Some("`collectgarbage` is not allowed in patterns"),
        "newproxy" => Some("`newproxy` is not allowed in patterns"),
        "getfenv" | "setfenv" => Some("environment manipulation is not allowed in patterns"),
        _ => None,
    }
}

/// Static pre-admission check run before any Lua state is created.
///
/// Rejects disallowed library access (`os`, `io`, `package`, `debug`, `io.`,
/// `string.dump`, etc.) with a line-numbered diagnostic. Comments and string
/// literals are ignored so prose such as `Status("os.execute")` is allowed.
pub fn static_check(source: &str) -> Result<(), ScriptError> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(ScriptError::Invalid(format!(
            "pattern source is too large ({} bytes, maximum {} bytes)",
            source.len(),
            MAX_SOURCE_BYTES
        )));
    }

    let tokens = lex_tokens(source);
    for (index, token) in tokens.iter().enumerate() {
        let TokenKind::Ident(ident) = &token.kind else {
            continue;
        };

        if let Some(reason) = disallowed_identifier_reason(ident) {
            return Err(ScriptError::Invalid(format!(
                "disallowed token `{ident}` at line {}: {reason}",
                token.line
            )));
        }

        if ident == "string" {
            if let (Some(next), Some(method)) = (tokens.get(index + 1), tokens.get(index + 2)) {
                let is_dot = matches!(next.kind, TokenKind::Punct('.'));
                let is_dump = matches!(&method.kind, TokenKind::Ident(name) if name == "dump");
                if is_dot && is_dump {
                    return Err(ScriptError::Invalid(format!(
                        "disallowed call `string.dump` at line {}: bytecode serialization is unavailable in patterns",
                        token.line
                    )));
                }
            }
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// `@Settings` JSON comment extraction
// ---------------------------------------------------------------------------

fn strip_trailing_long_bracket_close(text: &str) -> &str {
    let trimmed = text.trim_end();
    let Some(bytes) = trimmed.as_bytes().strip_suffix(b"]") else {
        return trimmed;
    };
    let _ = bytes;
    let all = trimmed.as_bytes();
    let mut i = all.len() - 1;
    while i > 0 && all[i - 1] == b'=' {
        i -= 1;
    }
    if i > 0 && all[i - 1] == b']' {
        trimmed[..i - 1].trim_end()
    } else {
        trimmed
    }
}

fn json_object_balanced(text: &str) -> bool {
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    let mut saw_open = false;
    for ch in text.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => {
                depth += 1;
                saw_open = true;
            }
            '}' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    saw_open && depth == 0 && !in_string
}

/// Extract the JSON object following an `@Settings` directive in a comment.
///
/// Supports both single-line (`-- @Settings {"yaw": 0}`) and multi-line
/// comment blocks:
///
/// ```lua
/// -- @Settings {
/// --   "yaw": 0,
/// --   "length": 24
/// -- }
/// ```
///
/// Returns `Ok(None)` when no `@Settings` directive is present and an error if
/// the directive exists but does not contain a valid JSON object.
pub fn extract_settings_comment(source: &str) -> Result<Option<Value>, ScriptError> {
    let lines: Vec<&str> = source.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with("--") {
            continue;
        }
        let Some(directive_at) = trimmed.find("@Settings") else {
            continue;
        };
        let first_rest = &trimmed[directive_at + "@Settings".len()..];
        let mut text = strip_trailing_long_bracket_close(first_rest)
            .trim()
            .to_string();

        let mut consumed = 1usize;
        while !json_object_balanced(&text) && index + consumed < lines.len() && consumed < 128 {
            let next = lines[index + consumed].trim();
            if !next.is_empty() && !next.starts_with("--") {
                break;
            }
            let stripped = next.strip_prefix("--").unwrap_or(next).trim_start();
            let stripped = strip_trailing_long_bracket_close(stripped);
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(stripped);
            consumed += 1;
            if text.len() > MAX_SETTINGS_BYTES {
                return Err(ScriptError::Invalid(format!(
                    "@Settings JSON at line {} is too large (maximum {} bytes)",
                    index + 1,
                    MAX_SETTINGS_BYTES
                )));
            }
        }

        let trimmed_json = text.trim();
        if trimmed_json.is_empty() || !trimmed_json.starts_with('{') {
            return Err(ScriptError::Invalid(format!(
                "invalid @Settings JSON at line {}: expected a JSON object",
                index + 1
            )));
        }
        let value: Value = serde_json::from_str(trimmed_json).map_err(|err| {
            ScriptError::Invalid(format!(
                "invalid @Settings JSON at line {}: {err}",
                index + 1
            ))
        })?;
        if !value.is_object() {
            return Err(ScriptError::Invalid(format!(
                "invalid @Settings JSON at line {}: expected a JSON object",
                index + 1
            )));
        }
        return Ok(Some(value));
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// Path lookup for QueryState / QuerySetting
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum PathSegment {
    Key(String),
    Index(usize),
}

fn parse_path(path: &str) -> Vec<PathSegment> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut chars = path.chars().peekable();
    let push_key = |segments: &mut Vec<PathSegment>, current: &mut String| {
        if !current.is_empty() {
            segments.push(PathSegment::Key(std::mem::take(current)));
        }
    };
    while let Some(ch) = chars.next() {
        match ch {
            '.' => push_key(&mut segments, &mut current),
            '[' => {
                push_key(&mut segments, &mut current);
                let mut bracket = String::new();
                for inner in chars.by_ref() {
                    if inner == ']' {
                        break;
                    }
                    bracket.push(inner);
                }
                let bracket = bracket.trim();
                let unquoted = bracket.trim_matches(|c| c == '"' || c == '\'');
                if let Ok(index) = unquoted.parse::<usize>() {
                    segments.push(PathSegment::Index(index));
                } else if !unquoted.is_empty() {
                    segments.push(PathSegment::Key(unquoted.to_string()));
                }
            }
            _ => current.push(ch),
        }
    }
    push_key(&mut segments, &mut current);
    segments
}

fn lookup_in_map<'a>(map: &'a BTreeMap<String, Value>, path: &str) -> Option<&'a Value> {
    let segments = parse_path(path);
    let (first, rest) = segments.split_first()?;
    let PathSegment::Key(key) = first else {
        return None;
    };
    let mut value = map.get(key)?;
    for segment in rest {
        value = match (segment, value) {
            (PathSegment::Key(key), Value::Object(object)) => object.get(key)?,
            (PathSegment::Index(index), Value::Array(array)) => array.get(*index)?,
            (PathSegment::Key(key), Value::Array(array)) => {
                let index = key.parse::<usize>().ok()?;
                array.get(index)?
            }
            _ => return None,
        };
    }
    Some(value)
}

// ---------------------------------------------------------------------------
// Helpers for Lua callback argument validation
// ---------------------------------------------------------------------------

fn runtime_error(message: impl Into<String>) -> mlua::Error {
    mlua::Error::RuntimeError(message.into())
}

fn expect_string_arg(args: &MultiValue, index: usize, api: &str) -> mlua::Result<String> {
    match args.get(index) {
        Some(LuaValue::String(value)) => Ok(value.to_str()?.to_string()),
        Some(other) => Err(runtime_error(format!(
            "{api}: expected a string for argument {}, got {}",
            index + 1,
            other.type_name()
        ))),
        None => Err(runtime_error(format!(
            "{api}: missing argument {} (expected a string)",
            index + 1
        ))),
    }
}

fn expect_number_arg(args: &MultiValue, index: usize, api: &str) -> mlua::Result<f64> {
    match args.get(index) {
        Some(LuaValue::Integer(value)) => Ok(*value as f64),
        Some(LuaValue::Number(value)) => Ok(*value),
        Some(other) => Err(runtime_error(format!(
            "{api}: expected a number for argument {}, got {}",
            index + 1,
            other.type_name()
        ))),
        None => Err(runtime_error(format!(
            "{api}: missing argument {} (expected a number)",
            index + 1
        ))),
    }
}

fn expect_integer_arg(args: &MultiValue, index: usize, api: &str) -> mlua::Result<i64> {
    let value = expect_number_arg(args, index, api)?;
    if !value.is_finite() || value.fract() != 0.0 {
        return Err(runtime_error(format!(
            "{api}: argument {} must be an integer",
            index + 1
        )));
    }
    if value < i64::MIN as f64 || value > i64::MAX as f64 {
        return Err(runtime_error(format!(
            "{api}: argument {} is out of range",
            index + 1
        )));
    }
    Ok(value as i64)
}

fn expect_bool_arg(args: &MultiValue, index: usize, api: &str) -> mlua::Result<bool> {
    match args.get(index) {
        Some(LuaValue::Boolean(value)) => Ok(*value),
        Some(other) => Err(runtime_error(format!(
            "{api}: expected a boolean for argument {}, got {}",
            index + 1,
            other.type_name()
        ))),
        None => Err(runtime_error(format!(
            "{api}: missing argument {} (expected a boolean)",
            index + 1
        ))),
    }
}

fn validate_studs_value(studs: f64, api: &str) -> mlua::Result<f32> {
    if !studs.is_finite() {
        return Err(runtime_error(format!("{api}: studs must be finite")));
    }
    if studs <= 0.0 {
        return Err(runtime_error(format!(
            "{api}: studs must be greater than 0"
        )));
    }
    if studs > MAX_STUDS_PER_ACTION as f64 {
        return Err(runtime_error(format!(
            "{api}: studs {studs} exceeds maximum {MAX_STUDS_PER_ACTION}"
        )));
    }
    Ok(studs as f32)
}

fn expect_studs_arg(args: &MultiValue, index: usize, api: &str) -> mlua::Result<f32> {
    let value = expect_number_arg(args, index, api)?;
    validate_studs_value(value, api)
}

fn expect_sleep_ms_arg(
    args: &MultiValue,
    index: usize,
    api: &str,
    max_sleep_ms: u64,
) -> mlua::Result<u64> {
    let value = expect_integer_arg(args, index, api)?;
    if value < 0 {
        return Err(runtime_error(format!(
            "{api}: milliseconds must not be negative"
        )));
    }
    let ms = value as u64;
    if ms > max_sleep_ms {
        return Err(runtime_error(format!(
            "{api}: sleep {ms} ms exceeds max_sleep_ms {max_sleep_ms}"
        )));
    }
    Ok(ms)
}

fn canonical_direction(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "forward" => Some("Forward"),
        "backward" => Some("Backward"),
        "left" => Some("Left"),
        "right" => Some("Right"),
        _ => None,
    }
}

fn directions_are_opposite(a: &str, b: &str) -> bool {
    matches!(
        (a, b),
        ("Forward", "Backward") | ("Backward", "Forward") | ("Left", "Right") | ("Right", "Left")
    )
}

fn parse_direction_value(value: Option<&LuaValue>, api: &str) -> mlua::Result<String> {
    let value = value.ok_or_else(|| runtime_error(format!("{api}: missing direction argument")))?;
    match value {
        LuaValue::String(text) => {
            let raw = text.to_str()?;
            let canonical = canonical_direction(&raw).ok_or_else(|| {
                runtime_error(format!(
                    "{api}: expected a direction (Direction.Forward/Backward/Left/Right), got \"{raw}\""
                ))
            })?;
            Ok(canonical.to_string())
        }
        LuaValue::Table(table) => {
            let mut directions: Vec<&'static str> = Vec::new();
            for item in table.clone().sequence_values::<LuaValue>() {
                let item = item?;
                let LuaValue::String(text) = item else {
                    return Err(runtime_error(format!(
                        "{api}: expected direction values in table, got {}",
                        item.type_name()
                    )));
                };
                let raw = text.to_str()?;
                let canonical = canonical_direction(&raw).ok_or_else(|| {
                    runtime_error(format!(
                        "{api}: expected direction values in table, got \"{raw}\""
                    ))
                })?;
                if directions.contains(&canonical) {
                    return Err(runtime_error(format!(
                        "{api}: duplicate direction {canonical} in table"
                    )));
                }
                if directions
                    .iter()
                    .any(|existing| directions_are_opposite(existing, canonical))
                {
                    return Err(runtime_error(format!(
                        "{api}: opposite directions cannot be combined (got {canonical})"
                    )));
                }
                directions.push(canonical);
            }
            if directions.is_empty() {
                return Err(runtime_error(format!(
                    "{api}: expected direction values in table, got empty table"
                )));
            }
            if directions.len() > 2 {
                return Err(runtime_error(format!(
                    "{api}: at most two directions may be combined"
                )));
            }
            Ok(directions.join("+"))
        }
        other => Err(runtime_error(format!(
            "{api}: expected a direction or table of directions, got {}",
            other.type_name()
        ))),
    }
}

const KEY_NAMES: [&str; 20] = [
    "Forward", "Backward", "Left", "Right", "W", "A", "S", "D", "E", "Space", "RotLeft",
    "RotRight", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Shift",
];

fn canonical_key(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    KEY_NAMES
        .iter()
        .copied()
        .find(|candidate| candidate.eq_ignore_ascii_case(trimmed))
}

fn expect_key_arg(args: &MultiValue, index: usize, api: &str) -> mlua::Result<String> {
    let raw = expect_string_arg(args, index, api)?;
    canonical_key(&raw)
        .map(str::to_owned)
        .ok_or_else(|| runtime_error(format!("{api}: unknown key \"{raw}\"")))
}

// ---------------------------------------------------------------------------
// Runtime guards shared between API callbacks and the instruction hook
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct RunGuards {
    exit_requested: Rc<Cell<bool>>,
    exit_reason: Rc<RefCell<Option<String>>>,
    tripped: Rc<RefCell<Option<String>>>,
}

impl RunGuards {
    fn new() -> Self {
        Self {
            exit_requested: Rc::new(Cell::new(false)),
            exit_reason: Rc::new(RefCell::new(None)),
            tripped: Rc::new(RefCell::new(None)),
        }
    }

    fn check(&self) -> mlua::Result<()> {
        if let Some(message) = self.tripped.borrow().as_ref() {
            return Err(runtime_error(message.clone()));
        }
        if self.exit_requested.get() {
            return Err(runtime_error(EXIT_SENTINEL));
        }
        Ok(())
    }

    fn trip(&self, message: String) {
        let mut slot = self.tripped.borrow_mut();
        if slot.is_none() {
            *slot = Some(message);
        }
    }

    fn tripped_message(&self) -> Option<String> {
        self.tripped.borrow().clone()
    }

    fn request_exit(&self, reason: Option<String>) {
        self.exit_requested.set(true);
        if let Some(reason) = reason {
            *self.exit_reason.borrow_mut() = Some(reason);
        }
    }

    fn exit_reason(&self) -> Option<String> {
        self.exit_reason.borrow().clone()
    }
}

/// Mutable state captured by every pattern API callback.
struct ExecState {
    metadata: LuaPatternMetadata,
    steps: Vec<FlatStep>,
    budget: LuaBudget,
    /// Backing values behind the read-only `Pattern` proxy table.
    pattern_values: Table,
    state_map: BTreeMap<String, Value>,
    settings_map: BTreeMap<String, Value>,
}

fn push_step(state: &mut ExecState, step: FlatStep) -> mlua::Result<()> {
    let max_steps = state.budget.max_steps;
    if state.steps.len() as u32 >= max_steps {
        return Err(runtime_error(format!(
            "step budget exceeded: pattern may emit at most {max_steps} steps"
        )));
    }
    state.steps.push(step);
    Ok(())
}

// ---------------------------------------------------------------------------
// Lua environment construction and API binding
// ---------------------------------------------------------------------------

fn create_readonly_table(
    lua: &Lua,
    initializer: impl FnOnce(&Table) -> mlua::Result<()>,
) -> mlua::Result<(Table, Table)> {
    let values = lua.create_table()?;
    initializer(&values)?;
    let proxy = lua.create_table()?;
    let meta = lua.create_table()?;
    meta.raw_set("__index", values.clone())?;
    meta.raw_set(
        "__newindex",
        lua.create_function(|_, _: MultiValue| -> mlua::Result<()> {
            Err(runtime_error("attempt to modify a read-only table"))
        })?,
    )?;
    meta.raw_set("__metatable", "protected")?;
    proxy.set_metatable(Some(meta));
    Ok((proxy, values))
}

fn create_sandbox_lua(budget: &LuaBudget) -> Result<Lua, ScriptError> {
    let lua = Lua::new_with(StdLib::NONE, LuaOptions::default()).map_err(map_lua_error)?;
    lua.set_memory_limit(budget.max_memory_bytes)
        .map_err(map_lua_error)?;
    lua.load_std_libs(StdLib::TABLE | StdLib::MATH | StdLib::STRING)
        .map_err(map_lua_error)?;

    let globals = lua.globals();
    // `luaopen_base` always runs in Lua 5.4 states; strip everything outside
    // the deliberately safe subset. `table`, `math`, and `string` stay.
    for name in [
        "dofile",
        "loadfile",
        "load",
        "loadstring",
        "require",
        "collectgarbage",
        "getfenv",
        "setfenv",
        "rawset",
        "rawget",
        "rawequal",
        "rawlen",
        "getmetatable",
        "setmetatable",
        "print",
        "warn",
    ] {
        globals
            .raw_set(name, LuaValue::Nil)
            .map_err(map_lua_error)?;
    }

    // `string.dump` ships inside Lua's string library; remove it explicitly.
    let string_library: Table = globals.get("string").map_err(map_lua_error)?;
    string_library
        .raw_set("dump", LuaValue::Nil)
        .map_err(map_lua_error)?;

    // Lua 5.4 renamed global `unpack` to `table.unpack`; provide the safe
    // alias advertised by the pattern API.
    let table_library: Table = globals.get("table").map_err(map_lua_error)?;
    let unpack: LuaValue = table_library.raw_get("unpack").map_err(map_lua_error)?;
    globals.raw_set("unpack", unpack).map_err(map_lua_error)?;

    // Seed the PRNG so dry-run previews of patterns are deterministic.
    let math_library: Table = globals.get("math").map_err(map_lua_error)?;
    let randomseed: Function = math_library.raw_get("randomseed").map_err(map_lua_error)?;
    randomseed
        .call::<()>((0x4e50_5049u32, 0u32))
        .map_err(map_lua_error)?;

    Ok(lua)
}

fn install_enum_tables(
    lua: &Lua,
    globals: &Table,
    metadata: &LuaPatternMetadata,
    context: &LuaPatternContext,
) -> mlua::Result<Table> {
    let (direction_view, _direction_values) = create_readonly_table(lua, |values| {
        for name in ["Forward", "Backward", "Left", "Right"] {
            values.raw_set(name, name)?;
        }
        Ok(())
    })?;
    globals.raw_set("Direction", direction_view)?;

    let (key_view, _key_values) = create_readonly_table(lua, |values| {
        for name in KEY_NAMES {
            values.raw_set(name, name)?;
        }
        Ok(())
    })?;
    globals.raw_set("Key", key_view)?;

    let (pattern_view, pattern_values) = create_readonly_table(lua, |values| {
        values.raw_set("Alignment", metadata.alignment)?;
        values.raw_set("Iteration", context.iteration)?;
        values.raw_set("Interrupt", context.interrupt)?;
        values.raw_set("Length", metadata.length)?;
        values.raw_set("Width", metadata.width)?;
        values.raw_set("Repetitions", metadata.repetitions)?;
        Ok(())
    })?;
    globals.raw_set("Pattern", pattern_view)?;
    Ok(pattern_values)
}

fn install_api(
    lua: &Lua,
    globals: &Table,
    state: &Rc<RefCell<ExecState>>,
    guards: &RunGuards,
) -> mlua::Result<()> {
    // ---- metadata ------------------------------------------------------
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "SetName",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let raw = expect_string_arg(&args, 0, "SetName")?;
                let name = raw.trim();
                if name.is_empty() {
                    return Err(runtime_error("SetName: name must not be empty"));
                }
                if name.chars().count() > MAX_PATTERN_NAME_LEN {
                    return Err(runtime_error(format!(
                        "SetName: name must be at most {MAX_PATTERN_NAME_LEN} characters"
                    )));
                }
                if name.chars().any(char::is_control) {
                    return Err(runtime_error(
                        "SetName: name must not contain control characters",
                    ));
                }
                state.borrow_mut().metadata.name = name.to_string();
                Ok(())
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "SetLength",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let value = expect_number_arg(&args, 0, "SetLength")?;
                if !value.is_finite() || value < 0.0 || value > MAX_STUDS_PER_ACTION as f64 {
                    return Err(runtime_error(format!(
                        "SetLength: length must be between 0 and {MAX_STUDS_PER_ACTION}"
                    )));
                }
                let mut state = state.borrow_mut();
                state.metadata.length = value as f32;
                let stored = state.metadata.length;
                state.pattern_values.raw_set("Length", stored)?;
                Ok(())
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "SetWidth",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let value = expect_number_arg(&args, 0, "SetWidth")?;
                if !value.is_finite() || value < 0.0 || value > MAX_STUDS_PER_ACTION as f64 {
                    return Err(runtime_error(format!(
                        "SetWidth: width must be between 0 and {MAX_STUDS_PER_ACTION}"
                    )));
                }
                let mut state = state.borrow_mut();
                state.metadata.width = value as f32;
                let stored = state.metadata.width;
                state.pattern_values.raw_set("Width", stored)?;
                Ok(())
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "SetRepetitions",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let value = expect_integer_arg(&args, 0, "SetRepetitions")?;
                if !(1..=1024).contains(&value) {
                    return Err(runtime_error(
                        "SetRepetitions: repetitions must be between 1 and 1024",
                    ));
                }
                let mut state = state.borrow_mut();
                state.metadata.repetitions = value as u32;
                let stored = state.metadata.repetitions;
                state.pattern_values.raw_set("Repetitions", stored)?;
                Ok(())
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "SetAlignment",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let value = expect_number_arg(&args, 0, "SetAlignment")?;
                if !value.is_finite() || value < 0.0 || value > MAX_STUDS_PER_ACTION as f64 {
                    return Err(runtime_error(format!(
                        "SetAlignment: alignment must be between 0 and {MAX_STUDS_PER_ACTION}"
                    )));
                }
                let mut state = state.borrow_mut();
                state.metadata.alignment = value as f32;
                let stored = state.metadata.alignment;
                state.pattern_values.raw_set("Alignment", stored)?;
                Ok(())
            })?,
        )?;
    }

    // ---- movement ------------------------------------------------------
    for (api_name, make_step) in [
        (
            "Walk",
            (|direction, studs| FlatStep::Walk { direction, studs }) as fn(String, f32) -> FlatStep,
        ),
        ("WalkAsync", |direction, studs| FlatStep::WalkAsync {
            direction,
            studs,
        }),
        ("WalkAlign", |direction, studs| FlatStep::WalkAlign {
            direction,
            studs,
        }),
    ] {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            api_name,
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                if args.len() < 2 {
                    return Err(runtime_error(format!(
                        "{api_name}: expected (direction, studs)"
                    )));
                }
                let direction = parse_direction_value(args.front(), api_name)?;
                let studs = expect_studs_arg(&args, 1, api_name)?;
                let mut state = state.borrow_mut();
                push_step(&mut state, make_step(direction, studs))
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "Sleep",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let mut state = state.borrow_mut();
                let ms = expect_sleep_ms_arg(&args, 0, "Sleep", state.budget.max_sleep_ms)?;
                push_step(&mut state, FlatStep::Sleep { ms })
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "SleepStuds",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let studs = expect_studs_arg(&args, 0, "SleepStuds")?;
                let mut state = state.borrow_mut();
                push_step(&mut state, FlatStep::SleepStuds { studs })
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "SleepAlign",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let mut state = state.borrow_mut();
                let ms = expect_sleep_ms_arg(&args, 0, "SleepAlign", state.budget.max_sleep_ms)?;
                push_step(&mut state, FlatStep::SleepAlign { ms })
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "Jump",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                if let Some(extra) = args.front() {
                    if !matches!(extra, LuaValue::Nil | LuaValue::Table(_)) {
                        return Err(runtime_error(format!(
                            "Jump: optional argument must be a table, got {}",
                            extra.type_name()
                        )));
                    }
                }
                let mut state = state.borrow_mut();
                push_step(&mut state, FlatStep::Jump)
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "Parachute",
            lua.create_function(move |_lua, _args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let mut state = state.borrow_mut();
                push_step(&mut state, FlatStep::Parachute)
            })?,
        )?;
    }

    // ---- keys and camera ----------------------------------------------
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "KeyDown",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let key = expect_key_arg(&args, 0, "KeyDown")?;
                let mut state = state.borrow_mut();
                push_step(&mut state, FlatStep::KeyDown { key })
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "KeyUp",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let key = expect_key_arg(&args, 0, "KeyUp")?;
                let mut state = state.borrow_mut();
                push_step(&mut state, FlatStep::KeyUp { key })
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "KeyPress",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                if args.len() > 2 {
                    return Err(runtime_error("KeyPress: expected (key, hold_ms?)"));
                }
                let key = expect_key_arg(&args, 0, "KeyPress")?;
                let mut state = state.borrow_mut();
                let hold_ms = match args.get(1) {
                    None | Some(LuaValue::Nil) => 0,
                    Some(_) => {
                        expect_sleep_ms_arg(&args, 1, "KeyPress", state.budget.max_sleep_ms)?
                    }
                };
                push_step(&mut state, FlatStep::KeyPress { key, hold_ms })
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "SetYaw",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let value = expect_integer_arg(&args, 0, "SetYaw")?;
                if !(0..=7).contains(&value) {
                    return Err(runtime_error("SetYaw: yaw must be between 0 and 7"));
                }
                let mut state = state.borrow_mut();
                push_step(&mut state, FlatStep::SetYaw { yaw: value as u8 })
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "SetPitch",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let value = expect_number_arg(&args, 0, "SetPitch")?;
                if !value.is_finite() || value.abs() > MAX_PITCH_DEGREES as f64 {
                    return Err(runtime_error(format!(
                        "SetPitch: pitch must be between -{MAX_PITCH_DEGREES} and {MAX_PITCH_DEGREES}"
                    )));
                }
                let mut state = state.borrow_mut();
                push_step(
                    &mut state,
                    FlatStep::SetPitch {
                        pitch: value as f32,
                    },
                )
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "SetShiftLock",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let enabled = expect_bool_arg(&args, 0, "SetShiftLock")?;
                let mut state = state.borrow_mut();
                push_step(&mut state, FlatStep::SetShiftLock { enabled })
            })?,
        )?;
    }

    // ---- queries and control -------------------------------------------
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "QueryState",
            lua.create_function(move |lua, args: MultiValue| -> mlua::Result<LuaValue> {
                guards.check()?;
                let path = expect_string_arg(&args, 0, "QueryState")?;
                let state = state.borrow();
                match lookup_in_map(&state.state_map, &path) {
                    Some(value) => lua.to_value(value),
                    None => Ok(LuaValue::Nil),
                }
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "QuerySetting",
            lua.create_function(move |lua, args: MultiValue| -> mlua::Result<LuaValue> {
                guards.check()?;
                let path = expect_string_arg(&args, 0, "QuerySetting")?;
                let state = state.borrow();
                match lookup_in_map(&state.settings_map, &path) {
                    Some(value) => lua.to_value(value),
                    None => Ok(LuaValue::Nil),
                }
            })?,
        )?;
    }
    {
        let state = Rc::clone(state);
        let guards = guards.clone();
        globals.raw_set(
            "Status",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let message = expect_string_arg(&args, 0, "Status")?;
                if message.len() > MAX_STATUS_CHARS {
                    return Err(runtime_error(format!(
                        "Status: message must be at most {MAX_STATUS_CHARS} characters"
                    )));
                }
                let mut state = state.borrow_mut();
                push_step(&mut state, FlatStep::Status { message })
            })?,
        )?;
    }
    {
        let guards = guards.clone();
        globals.raw_set(
            "Exit",
            lua.create_function(move |_lua, args: MultiValue| -> mlua::Result<()> {
                guards.check()?;
                let reason = match args.front() {
                    None | Some(LuaValue::Nil) => None,
                    Some(LuaValue::String(text)) => {
                        let text = text.to_str()?.trim().to_string();
                        if text.len() > MAX_STATUS_CHARS {
                            return Err(runtime_error(format!(
                                "Exit: reason must be at most {MAX_STATUS_CHARS} characters"
                            )));
                        }
                        if text.is_empty() {
                            None
                        } else {
                            Some(text)
                        }
                    }
                    Some(other) => {
                        return Err(runtime_error(format!(
                            "Exit: reason must be a string, got {}",
                            other.type_name()
                        )))
                    }
                };
                guards.request_exit(reason);
                Err(runtime_error(EXIT_SENTINEL))
            })?,
        )?;
    }

    // Replace base `pcall`/`xpcall` with wrappers that cannot swallow budget
    // aborts or `Exit()`. Ordinary Lua errors are still caught and returned
    // as `(false, message)` exactly like stock Lua.
    {
        let guards = guards.clone();
        globals.raw_set(
            "pcall",
            lua.create_function(move |lua, args: MultiValue| -> mlua::Result<MultiValue> {
                guards.check()?;
                let mut values = args.into_iter();
                let function = match values.next() {
                    Some(LuaValue::Function(function)) => function,
                    Some(other) => {
                        return Err(runtime_error(format!(
                            "pcall: expected a function as first argument, got {}",
                            other.type_name()
                        )))
                    }
                    None => {
                        return Err(runtime_error(
                            "pcall: expected a function as first argument",
                        ))
                    }
                };
                let call_args: MultiValue = values.collect();
                match function.call::<MultiValue>(call_args) {
                    Ok(results) => {
                        let mut out = MultiValue::with_capacity(results.len() + 1);
                        out.push_back(LuaValue::Boolean(true));
                        out.extend(results);
                        Ok(out)
                    }
                    Err(error) => {
                        if let Some(message) = guards.tripped_message() {
                            return Err(runtime_error(message));
                        }
                        if guards.exit_requested.get() {
                            return Err(runtime_error(EXIT_SENTINEL));
                        }
                        let message = format_lua_error(&error);
                        let mut out = MultiValue::with_capacity(2);
                        out.push_back(LuaValue::Boolean(false));
                        out.push_back(LuaValue::String(lua.create_string(&message)?));
                        Ok(out)
                    }
                }
            })?,
        )?;
    }
    {
        let guards = guards.clone();
        globals.raw_set(
            "xpcall",
            lua.create_function(move |lua, args: MultiValue| -> mlua::Result<MultiValue> {
                guards.check()?;
                let mut values = args.into_iter();
                let function = match values.next() {
                    Some(LuaValue::Function(function)) => function,
                    Some(other) => {
                        return Err(runtime_error(format!(
                            "xpcall: expected a function as first argument, got {}",
                            other.type_name()
                        )))
                    }
                    None => {
                        return Err(runtime_error(
                            "xpcall: expected a function as first argument",
                        ))
                    }
                };
                let handler = match values.next() {
                    Some(LuaValue::Function(handler)) => handler,
                    Some(other) => return Err(runtime_error(format!(
                        "xpcall: expected a message handler function as second argument, got {}",
                        other.type_name()
                    ))),
                    None => {
                        return Err(runtime_error(
                            "xpcall: expected a message handler function as second argument",
                        ))
                    }
                };
                let call_args: MultiValue = values.collect();
                match function.call::<MultiValue>(call_args) {
                    Ok(results) => {
                        let mut out = MultiValue::with_capacity(results.len() + 1);
                        out.push_back(LuaValue::Boolean(true));
                        out.extend(results);
                        Ok(out)
                    }
                    Err(error) => {
                        if let Some(message) = guards.tripped_message() {
                            return Err(runtime_error(message));
                        }
                        if guards.exit_requested.get() {
                            return Err(runtime_error(EXIT_SENTINEL));
                        }
                        let message = format_lua_error(&error);
                        let handled: LuaValue =
                            handler.call(LuaValue::String(lua.create_string(&message)?))?;
                        let mut out = MultiValue::with_capacity(2);
                        out.push_back(LuaValue::Boolean(false));
                        out.push_back(handled);
                        Ok(out)
                    }
                }
            })?,
        )?;
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Error formatting and final step validation
// ---------------------------------------------------------------------------

fn format_lua_error(error: &mlua::Error) -> String {
    match error {
        mlua::Error::RuntimeError(message) => message.clone(),
        mlua::Error::SyntaxError { message, .. } => format!("syntax error: {message}"),
        mlua::Error::CallbackError { cause, .. } => format_lua_error(cause),
        mlua::Error::WithContext { context, cause } => {
            format!("{context}: {}", format_lua_error(cause))
        }
        mlua::Error::MemoryError(message) => format!("memory limit exceeded: {message}"),
        other => other.to_string(),
    }
}

fn map_lua_error(error: mlua::Error) -> ScriptError {
    ScriptError::Lua(format_lua_error(&error))
}

fn validate_direction_string(direction: &str) -> Result<(), String> {
    let parts: Vec<&str> = direction.split('+').collect();
    if parts.is_empty() || parts.len() > 2 {
        return Err(format!("invalid direction combination `{direction}`"));
    }
    let mut seen: Vec<&str> = Vec::new();
    for part in parts {
        let canonical =
            canonical_direction(part).ok_or_else(|| format!("invalid direction `{part}`"))?;
        if canonical != part {
            return Err(format!("direction `{part}` is not canonical"));
        }
        if seen.contains(&canonical) {
            return Err(format!("duplicate direction `{canonical}`"));
        }
        if seen
            .iter()
            .any(|existing| directions_are_opposite(existing, canonical))
        {
            return Err(format!(
                "opposite directions cannot be combined in `{direction}`"
            ));
        }
        seen.push(canonical);
    }
    Ok(())
}

fn validate_flat_steps(steps: &[FlatStep], budget: &LuaBudget) -> Result<(), ScriptError> {
    if steps.len() as u32 > budget.max_steps {
        return Err(ScriptError::Invalid(format!(
            "expanded pattern exceeds max_steps {} (got {})",
            budget.max_steps,
            steps.len()
        )));
    }
    for (index, step) in steps.iter().enumerate() {
        let check_sleep = |ms: u64, label: &str| -> Result<(), ScriptError> {
            if ms > budget.max_sleep_ms {
                return Err(ScriptError::Invalid(format!(
                    "step {index}: {label} {ms} ms exceeds max_sleep_ms {}",
                    budget.max_sleep_ms
                )));
            }
            Ok(())
        };
        let check_key = |key: &str| -> Result<(), ScriptError> {
            if canonical_key(key).is_none() {
                return Err(ScriptError::Invalid(format!(
                    "step {index}: invalid key `{key}`"
                )));
            }
            Ok(())
        };
        let check_studs = |studs: f32, label: &str| -> Result<(), ScriptError> {
            if !studs.is_finite() || studs <= 0.0 || studs > MAX_STUDS_PER_ACTION {
                return Err(ScriptError::Invalid(format!(
                    "step {index}: {label} studs {studs} out of range"
                )));
            }
            Ok(())
        };
        match step {
            FlatStep::Sleep { ms } => check_sleep(*ms, "sleep")?,
            FlatStep::SleepAlign { ms } => check_sleep(*ms, "sleep_align")?,
            FlatStep::KeyPress { key, hold_ms } => {
                check_key(key)?;
                check_sleep(*hold_ms, "key_press hold")?;
            }
            FlatStep::KeyDown { key } | FlatStep::KeyUp { key } => check_key(key)?,
            FlatStep::Walk { direction, studs }
            | FlatStep::WalkAsync { direction, studs }
            | FlatStep::WalkAlign { direction, studs } => {
                validate_direction_string(direction)
                    .map_err(|reason| ScriptError::Invalid(format!("step {index}: {reason}")))?;
                check_studs(*studs, "walk")?;
            }
            FlatStep::SleepStuds { studs } => check_studs(*studs, "sleep_studs")?,
            FlatStep::SetPitch { pitch } => {
                if !pitch.is_finite() || pitch.abs() > MAX_PITCH_DEGREES {
                    return Err(ScriptError::Invalid(format!(
                        "step {index}: pitch {pitch} out of range"
                    )));
                }
            }
            FlatStep::SetYaw { yaw } => {
                if *yaw > 7 {
                    return Err(ScriptError::Invalid(format!(
                        "step {index}: set_yaw must be between 0 and 7"
                    )));
                }
            }
            FlatStep::Status { message } => {
                if message.len() > MAX_STATUS_CHARS {
                    return Err(ScriptError::Invalid(format!(
                        "step {index}: status message must be at most {MAX_STATUS_CHARS} characters"
                    )));
                }
            }
            FlatStep::Key { key, hold_ms } => {
                if key.trim().is_empty() || key.len() > 32 {
                    return Err(ScriptError::Invalid(format!(
                        "step {index}: key name must be 1..=32 characters"
                    )));
                }
                check_sleep(*hold_ms, "key hold")?;
            }
            FlatStep::MoveTo { x, y } => {
                if !x.is_finite()
                    || !y.is_finite()
                    || !(0.0..=1.0).contains(x)
                    || !(0.0..=1.0).contains(y)
                {
                    return Err(ScriptError::Invalid(format!(
                        "step {index}: move_to coordinates must be finite and normalized to [0.0, 1.0]"
                    )));
                }
            }
            FlatStep::WalkTo { vertex } => {
                if vertex.trim().is_empty() || vertex.len() > 64 {
                    return Err(ScriptError::Invalid(format!(
                        "step {index}: walk_to vertex must be 1..=64 characters"
                    )));
                }
            }
            FlatStep::Jump | FlatStep::Parachute | FlatStep::SetShiftLock { .. } => {}
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// LuaSandbox facade
// ---------------------------------------------------------------------------

/// Entry point for compiling and executing sandboxed Lua 5.4 patterns.
pub struct LuaSandbox;

impl LuaSandbox {
    /// Static admission check, `@Settings` extraction, sandboxed execution,
    /// and post-run validation in one call.
    ///
    /// Returns the pattern metadata and the validated flat step list. Never
    /// panics on malicious input: all static violations, Lua errors, memory
    /// exhaustion, and budget overruns are reported as [`ScriptError`].
    pub fn compile_and_expand(
        source: &str,
        context: &LuaPatternContext,
        budget: LuaBudget,
    ) -> Result<(LuaPatternMetadata, Vec<FlatStep>), ScriptError> {
        static_check(source)?;
        let settings_comment = extract_settings_comment(source)?;

        let lua = create_sandbox_lua(&budget)?;
        let globals = lua.globals();

        // Merge @Settings defaults with runtime-provided settings (runtime wins).
        let mut settings_map: BTreeMap<String, Value> = BTreeMap::new();
        if let Some(Value::Object(object)) = &settings_comment {
            for (key, value) in object {
                settings_map.insert(key.clone(), value.clone());
            }
        }
        for (key, value) in &context.settings {
            settings_map.insert(key.clone(), value.clone());
        }

        let initial_repetitions = if context.repetitions == 0 {
            1
        } else {
            context.repetitions
        };
        let metadata = LuaPatternMetadata {
            name: String::new(),
            length: context.length,
            width: context.width,
            repetitions: initial_repetitions,
            alignment: context.alignment,
            settings: None,
            source_path: None,
        };

        let pattern_values =
            install_enum_tables(&lua, &globals, &metadata, context).map_err(map_lua_error)?;

        let guards = RunGuards::new();
        let state = Rc::new(RefCell::new(ExecState {
            metadata,
            steps: Vec::new(),
            budget,
            pattern_values,
            state_map: context.state.clone(),
            settings_map,
        }));

        install_api(&lua, &globals, &state, &guards).map_err(map_lua_error)?;

        // Compile before installing the hook; parse work is bounded by the
        // source-size limit above.
        let chunk = lua
            .load(source)
            .set_name("=pattern")
            .into_function()
            .map_err(map_lua_error)?;

        // Install instruction-count / wall-clock / recursion / exit hook.
        let hook_guards = guards.clone();
        let hook_budget = budget;
        let hook_instructions = Rc::new(Cell::new(0u64));
        let started = Instant::now();
        let hook_instructions_handle = Rc::clone(&hook_instructions);
        let max_wall = Duration::from_millis(hook_budget.max_wall_ms);
        lua.set_hook(
            HookTriggers::new().every_nth_instruction(HOOK_INSTRUCTION_INTERVAL),
            move |lua, debug| {
                if hook_guards.exit_requested.get() {
                    return Err(runtime_error(EXIT_SENTINEL));
                }
                if let Some(message) = hook_guards.tripped_message() {
                    return Err(runtime_error(message));
                }

                if matches!(debug.event(), DebugEvent::Count) {
                    let used = hook_instructions_handle
                        .get()
                        .saturating_add(HOOK_INSTRUCTION_INTERVAL as u64);
                    hook_instructions_handle.set(used);
                    if used > hook_budget.max_instructions {
                        let message = format!(
                            "instruction budget exceeded ({} instructions)",
                            hook_budget.max_instructions
                        );
                        hook_guards.trip(message.clone());
                        return Err(runtime_error(message));
                    }
                }

                if started.elapsed() > max_wall {
                    let message = format!(
                        "wall-clock budget exceeded ({} ms)",
                        hook_budget.max_wall_ms
                    );
                    hook_guards.trip(message.clone());
                    return Err(runtime_error(message));
                }

                // Level 0 is the running function; an existing frame at
                // MAX_CALL_DEPTH means the script exceeded the allowed depth.
                if lua.inspect_stack(MAX_CALL_DEPTH).is_some() {
                    let message = format!("recursion depth limit exceeded ({MAX_CALL_DEPTH})");
                    hook_guards.trip(message.clone());
                    return Err(runtime_error(message));
                }

                Ok(VmState::Continue)
            },
        );

        let execution = chunk.call::<()>(());
        lua.remove_hook();

        if let Some(message) = guards.tripped_message() {
            return Err(ScriptError::Lua(message));
        }

        let exit_requested = guards.exit_requested.get();
        if !exit_requested {
            if let Err(error) = execution {
                return Err(ScriptError::Lua(format_lua_error(&error)));
            }
        }
        let _exit_reason = guards.exit_reason();

        let mut state = state.borrow_mut();
        if state.metadata.name.trim().is_empty() {
            return Err(ScriptError::Invalid(
                "pattern is missing SetName(\"...\")".to_owned(),
            ));
        }
        state.metadata.settings = settings_comment;
        validate_flat_steps(&state.steps, &budget)?;

        let metadata = state.metadata.clone();
        let steps = std::mem::take(&mut state.steps);
        Ok((metadata, steps))
    }

    /// Compile a pattern with the default context and default budget and
    /// return only its metadata. Intended for `nectarpilot lua-check` and
    /// library loading.
    pub fn check_pattern(source: &str) -> Result<LuaPatternMetadata, ScriptError> {
        let context = LuaPatternContext::default();
        let budget = LuaBudget::default();
        Self::compile_and_expand(source, &context, budget).map(|(metadata, _)| metadata)
    }

    /// Like [`Self::check_pattern`] but with an explicit context and budget.
    pub fn check_pattern_with_context(
        source: &str,
        context: &LuaPatternContext,
        budget: LuaBudget,
    ) -> Result<LuaPatternMetadata, ScriptError> {
        Self::compile_and_expand(source, context, budget).map(|(metadata, _)| metadata)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Instant;

    fn expand(source: &str) -> Result<(LuaPatternMetadata, Vec<FlatStep>), ScriptError> {
        LuaSandbox::compile_and_expand(source, &LuaPatternContext::default(), LuaBudget::default())
    }

    fn expand_with_budget(
        source: &str,
        budget: LuaBudget,
    ) -> Result<(LuaPatternMetadata, Vec<FlatStep>), ScriptError> {
        LuaSandbox::compile_and_expand(source, &LuaPatternContext::default(), budget)
    }

    fn expect_err(source: &str) -> ScriptError {
        match expand(source) {
            Ok(_) => panic!("expected pattern to fail, but it succeeded"),
            Err(error) => error,
        }
    }

    #[test]
    fn budget_defaults_match_contract() {
        let budget = LuaBudget::default();
        assert_eq!(budget.max_instructions, 100_000);
        assert_eq!(budget.max_steps, 512);
        assert_eq!(budget.max_sleep_ms, 10_000);
        assert_eq!(budget.max_wall_ms, 2_000);
        assert_eq!(budget.max_memory_bytes, 8 * 1024 * 1024);
    }

    #[test]
    fn metadata_setters_and_pattern_table() {
        let source = r#"
            SetName("Meta Test")
            SetLength(12.5)
            SetWidth(6)
            SetRepetitions(3)
            SetAlignment(8)
            Status(string.format("%s:%s:%s:%s", Pattern.Length, Pattern.Width, Pattern.Repetitions, Pattern.Alignment))
        "#;
        let (meta, steps) = expand(source).unwrap();
        assert_eq!(meta.name, "Meta Test");
        assert_eq!(meta.length, 12.5);
        assert_eq!(meta.width, 6.0);
        assert_eq!(meta.repetitions, 3);
        assert_eq!(meta.alignment, 8.0);
        assert_eq!(steps.len(), 1);
        match &steps[0] {
            FlatStep::Status { message } => assert_eq!(message, "12.5:6.0:3:8.0"),
            other => panic!("unexpected step {other:?}"),
        }
    }

    #[test]
    fn missing_set_name_is_rejected() {
        let error = expect_err("Status('no name')");
        assert!(error.to_string().contains("SetName"), "{error}");
    }

    #[test]
    fn all_api_actions_emit_expected_flat_steps() {
        let source = r#"
            SetName("API")
            SetYaw(3)
            SetPitch(-12.5)
            SetShiftLock(true)
            Walk(Direction.Forward, 32)
            Walk({Direction.Forward, Direction.Right}, 16.5)
            WalkAsync(Direction.Left, 8)
            WalkAlign(Direction.Backward, 4)
            Sleep(150)
            SleepStuds(12.5)
            SleepAlign(90)
            Jump()
            Parachute()
            KeyDown(Key.W)
            KeyUp(Key.Shift)
            KeyPress(Key.E)
            KeyPress(Key.One, 50)
            Status("hello")
        "#;
        let (_, steps) = expand(source).unwrap();
        let expected = vec![
            FlatStep::SetYaw { yaw: 3 },
            FlatStep::SetPitch { pitch: -12.5 },
            FlatStep::SetShiftLock { enabled: true },
            FlatStep::Walk {
                direction: "Forward".to_owned(),
                studs: 32.0,
            },
            FlatStep::Walk {
                direction: "Forward+Right".to_owned(),
                studs: 16.5,
            },
            FlatStep::WalkAsync {
                direction: "Left".to_owned(),
                studs: 8.0,
            },
            FlatStep::WalkAlign {
                direction: "Backward".to_owned(),
                studs: 4.0,
            },
            FlatStep::Sleep { ms: 150 },
            FlatStep::SleepStuds { studs: 12.5 },
            FlatStep::SleepAlign { ms: 90 },
            FlatStep::Jump,
            FlatStep::Parachute,
            FlatStep::KeyDown {
                key: "W".to_owned(),
            },
            FlatStep::KeyUp {
                key: "Shift".to_owned(),
            },
            FlatStep::KeyPress {
                key: "E".to_owned(),
                hold_ms: 0,
            },
            FlatStep::KeyPress {
                key: "One".to_owned(),
                hold_ms: 50,
            },
            FlatStep::Status {
                message: "hello".to_owned(),
            },
        ];
        assert_eq!(steps, expected);
    }

    #[test]
    fn every_key_enum_member_is_accepted() {
        let mut source = String::from("SetName(\"Keys\")\n");
        for name in KEY_NAMES {
            source.push_str(&format!("KeyPress(Key.{name})\n"));
        }
        let (_, steps) = expand(&source).unwrap();
        assert_eq!(steps.len(), KEY_NAMES.len());
        for (step, name) in steps.iter().zip(KEY_NAMES.iter()) {
            assert_eq!(
                step,
                &FlatStep::KeyPress {
                    key: (*name).to_owned(),
                    hold_ms: 0
                }
            );
        }
    }

    #[test]
    fn comments_and_strings_are_ignored_by_static_check() {
        let source = r#"
            -- os.execute("whoami") in a comment is fine
            --[[ io.open("x") string.dump require("os") ]]
            SetName("Clean")
            Status("os.execute and io.open are only words here")
            local text = "string.dump dofile loadfile package.loadlib"
            assert(type(text) == "string")
        "#;
        static_check(source).unwrap();
        let (_, steps) = expand(source).unwrap();
        assert_eq!(steps.len(), 1);
    }

    #[test]
    fn static_check_rejects_disallowed_tokens_with_line_numbers() {
        let cases = [
            ("os.execute(\"whoami\")", "os"),
            ("io.open(\"C:\\\\Windows\\\\win.ini\")", "io"),
            ("require(\"os\")", "require"),
            ("package.loadlib(\"x\", \"y\")", "package"),
            ("debug.getinfo(1)", "debug"),
            ("string.dump(function() end)", "string.dump"),
            ("dofile(\"x.lua\")", "dofile"),
            ("loadfile(\"x.lua\")", "loadfile"),
            ("loadlib", "loadlib"),
            ("collectgarbage()", "collectgarbage"),
            ("newproxy(true)", "newproxy"),
        ];
        for (source, needle) in cases {
            let error = static_check(source).unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains(needle),
                "expected {needle:?} in diagnostic for {source:?}, got {message:?}"
            );
            assert!(message.contains("line 1"), "{message}");
        }
        // Line number tracking with a leading blank line.
        let error = static_check("\n\nos.execute('hi')").unwrap_err();
        assert!(error.to_string().contains("line 3"), "{error}");
    }

    #[test]
    fn static_check_allows_obfuscated_global_lookup_for_runtime_defense() {
        // The token scanner intentionally does not catch string construction;
        // defense in depth happens at runtime because the libraries are absent.
        static_check("local mod = _G['o' .. 's']").unwrap();
    }

    // -- security sandbox escape tests ------------------------------------

    #[test]
    fn rejects_os_execute() {
        let error = expect_err("SetName('x')\nos.execute('whoami')");
        assert!(error.to_string().contains("os"), "{error}");
    }

    #[test]
    fn rejects_io_open() {
        let error = expect_err("SetName('x')\nio.open('C:\\\\Windows\\\\win.ini')");
        assert!(error.to_string().contains("io"), "{error}");
    }

    #[test]
    fn rejects_require() {
        let error = expect_err("SetName('x')\nrequire('os')");
        assert!(error.to_string().contains("require"), "{error}");
    }

    #[test]
    fn rejects_package_loadlib() {
        let error = expect_err("SetName('x')\npackage.loadlib('a', 'b')");
        assert!(error.to_string().contains("package"), "{error}");
    }

    #[test]
    fn rejects_debug_getinfo() {
        let error = expect_err("SetName('x')\ndebug.getinfo(1)");
        assert!(error.to_string().contains("debug"), "{error}");
    }

    #[test]
    fn rejects_string_dump() {
        let error = expect_err("SetName('x')\nlocal f = function() end\nstring.dump(f)");
        assert!(error.to_string().contains("string.dump"), "{error}");
    }

    #[test]
    fn rejects_dofile() {
        let error = expect_err("SetName('x')\ndofile('x.lua')");
        assert!(error.to_string().contains("dofile"), "{error}");
    }

    #[test]
    fn rejects_loadfile() {
        let error = expect_err("SetName('x')\nloadfile('x.lua')");
        assert!(error.to_string().contains("loadfile"), "{error}");
    }

    #[test]
    fn runtime_environment_has_no_dangerous_libraries() {
        let source = r#"
            SetName("Probe")
            local forbidden = {
                "os", "io", "debug", "package", "require", "dofile", "loadfile",
                "load", "loadstring", "collectgarbage", "newproxy", "rawset",
                "getmetatable", "setmetatable", "print", "coroutine", "utf8"
            }
            for _, name in ipairs(forbidden) do
                if _G[name] ~= nil then
                    error("leaked global: " .. name)
                end
            end
            if string["du" .. "mp"] ~= nil then
                error("leaked string.dump")
            end
            if _G["_G"]["o" .. "s"] ~= nil then
                error("leaked via _G")
            end
            local mod = _G["o" .. "s"]
            if mod ~= nil then
                error("os reachable through constructed key")
            end
            -- expected safe helpers must exist
            for _, name in ipairs({"pairs","ipairs","next","type","tostring","tonumber","pcall","xpcall","error","assert","select","unpack"}) do
                if _G[name] == nil then
                    error("missing safe helper: " .. name)
                end
            end
            assert(table.unpack ~= nil and string.format ~= nil and math.floor ~= nil)
            Status("sandbox clean")
        "#;
        static_check(source).unwrap();
        let (_, steps) = expand(source).unwrap();
        assert_eq!(steps.len(), 1);
    }

    #[test]
    fn runtime_constructed_os_access_fails_safely() {
        // Static check sees no `os` token. At runtime `_G["o".."s"]` is nil, so
        // attempting to call it must error as a normal Lua runtime error.
        let source = r#"
            SetName("Obfuscated")
            local mod = _G["o" .. "s"]
            mod.execute("whoami")
        "#;
        static_check(source).unwrap();
        let error = expect_err(source);
        assert!(
            matches!(error, ScriptError::Lua(_)),
            "expected Lua runtime error, got {error:?}"
        );
    }

    #[test]
    fn infinite_loop_is_aborted_by_instruction_budget() {
        let started = Instant::now();
        let error = expect_err("SetName('loop')\nwhile true do end");
        let elapsed = started.elapsed();
        assert!(
            error.to_string().contains("instruction budget exceeded"),
            "{error}"
        );
        assert!(
            elapsed < Duration::from_secs(2),
            "loop took too long: {elapsed:?}"
        );
    }

    #[test]
    fn pcall_cannot_swallow_budget_abort() {
        let error = expect_err(
            "SetName('sneaky')\nwhile true do\n  local ok = pcall(function() while true do end end)\n  if ok then break end\nend\nStatus('escaped')",
        );
        assert!(
            error.to_string().contains("instruction budget exceeded"),
            "{error}"
        );
    }

    #[test]
    fn recursion_is_aborted_by_depth_budget() {
        let source = r#"
            SetName("Recursive")
            local function dive(n)
                return dive(n + 1) + 0
            end
            dive(1)
        "#;
        let error = expect_err(source);
        let message = error.to_string();
        assert!(
            message.contains("recursion depth limit exceeded")
                || message.contains("instruction budget exceeded")
                || message.contains("stack overflow")
                || message.contains("C stack overflow"),
            "expected recursion/stack error, got {message}"
        );
    }

    #[test]
    fn wall_clock_budget_is_enforced() {
        let budget = LuaBudget {
            max_instructions: u64::MAX / 4,
            max_wall_ms: 25,
            ..LuaBudget::default()
        };
        let started = Instant::now();
        let error = match expand_with_budget("SetName('slow')\nwhile true do end", budget) {
            Ok(_) => panic!("expected wall-clock timeout"),
            Err(error) => error,
        };
        assert!(
            error.to_string().contains("wall-clock budget exceeded"),
            "{error}"
        );
        // Allow generous scheduling slack while still proving it stopped.
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn huge_sleep_is_rejected() {
        let error = expect_err("SetName('sleepy')\nSleep(999999)");
        assert!(
            error.to_string().contains("exceeds max_sleep_ms"),
            "{error}"
        );
        let error = expect_err("SetName('sleepy')\nSleepAlign(999999)");
        assert!(
            error.to_string().contains("exceeds max_sleep_ms"),
            "{error}"
        );
        let error = expect_err("SetName('sleepy')\nKeyPress(Key.E, 999999)");
        assert!(
            error.to_string().contains("exceeds max_sleep_ms"),
            "{error}"
        );
    }

    #[test]
    fn step_flood_is_rejected() {
        let source = r#"
            SetName("Flood")
            for i = 1, 2000 do
                Walk(Direction.Forward, 4)
            end
        "#;
        let error = expect_err(source);
        assert!(
            error.to_string().contains("step budget exceeded"),
            "{error}"
        );

        // A smaller custom step cap is respected too.
        let budget = LuaBudget {
            max_steps: 3,
            ..LuaBudget::default()
        };
        let error = match expand_with_budget(
            "SetName('Flood')\nfor i = 1, 4 do Walk(Direction.Forward, 4) end",
            budget,
        ) {
            Ok(_) => panic!("expected step budget error"),
            Err(error) => error,
        };
        assert!(
            error.to_string().contains("step budget exceeded"),
            "{error}"
        );
    }

    #[test]
    fn memory_bomb_is_rejected() {
        let source = r#"
            SetName("Bomb")
            local chunks = {}
            for i = 1, 64 do
                chunks[i] = string.rep("x", 1024 * 1024)
            end
        "#;
        let started = Instant::now();
        let error = expect_err(source);
        let message = error.to_string().to_lowercase();
        assert!(
            message.contains("memory")
                || message.contains("budget")
                || message.contains("not enough"),
            "expected memory-related error, got {message}"
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn single_large_string_allocation_is_rejected() {
        let budget = LuaBudget {
            max_memory_bytes: 2 * 1024 * 1024,
            ..LuaBudget::default()
        };
        let error = match expand_with_budget(
            "SetName('Bomb')\nlocal s = string.rep('x', 16 * 1024 * 1024)\nStatus(s)",
            budget,
        ) {
            Ok(_) => panic!("expected memory error"),
            Err(error) => error,
        };
        let message = error.to_string().to_lowercase();
        assert!(
            message.contains("memory")
                || message.contains("not enough")
                || message.contains("budget"),
            "expected memory-related error, got {message}"
        );
    }

    // -- API validation tests ---------------------------------------------

    #[test]
    fn invalid_arguments_are_rejected() {
        let bad_cases = [
            "SetName('x')\nSetYaw(8)",
            "SetName('x')\nSetYaw(-1)",
            "SetName('x')\nSetYaw('3')",
            "SetName('x')\nSetPitch(100)",
            "SetName('x')\nSetPitch(0/0)",
            "SetName('x')\nWalk(Direction.Forward, 0)",
            "SetName('x')\nWalk(Direction.Forward, -5)",
            "SetName('x')\nWalk(Direction.Forward, 0/0)",
            "SetName('x')\nWalk(Direction.Forward, 100001)",
            "SetName('x')\nWalk('Sideways', 10)",
            "SetName('x')\nWalk({Direction.Forward, Direction.Backward}, 10)",
            "SetName('x')\nWalk({}, 10)",
            "SetName('x')\nWalk({Direction.Forward, Direction.Forward}, 10)",
            "SetName('x')\nSleep(-1)",
            "SetName('x')\nSleep(1.5)",
            "SetName('x')\nKeyDown('NotAKey')",
            "SetName('x')\nSetShiftLock('yes')",
            "SetName('x')\nSetRepetitions(0)",
            "SetName('x')\nSetLength(-3)",
            "SetName('x')\nSetWidth(0/0)",
            "SetName('x')\nSetAlignment(-1)",
            "SetName('x')\nStatus(string.rep('a', 201))",
            "",
            "SetName('')",
            "SetName('x')\nSleep()",
            "SetName('x')\nWalk(Direction.Forward)",
        ];
        for source in bad_cases {
            let result = expand(source);
            assert!(result.is_err(), "expected error for source: {source}");
        }
    }

    #[test]
    fn status_length_limit_allows_exactly_200_chars() {
        let source = format!(
            "SetName('x')\nStatus(string.rep('a', {}))",
            MAX_STATUS_CHARS
        );
        let (_, steps) = expand(&source).unwrap();
        assert_eq!(steps.len(), 1);
    }

    #[test]
    fn exit_stops_execution_cleanly() {
        let source = r#"
            SetName("Exit Test")
            Walk(Direction.Forward, 10)
            Exit("leaving early")
            Walk(Direction.Forward, 99)
            Status("unreachable")
        "#;
        let (meta, steps) = expand(source).unwrap();
        assert_eq!(meta.name, "Exit Test");
        assert_eq!(
            steps,
            vec![FlatStep::Walk {
                direction: "Forward".to_owned(),
                studs: 10.0
            }]
        );
    }

    #[test]
    fn exit_without_reason_and_inside_pcall_still_stops() {
        let source = r#"
            SetName("Exit Pcall")
            Walk(Direction.Left, 5)
            pcall(function() Exit() end)
            Walk(Direction.Right, 5)
        "#;
        let (_, steps) = expand(source).unwrap();
        assert_eq!(
            steps,
            vec![FlatStep::Walk {
                direction: "Left".to_owned(),
                studs: 5.0
            }]
        );
    }

    #[test]
    fn exit_with_non_string_reason_is_rejected() {
        let error = expect_err("SetName('x')\nExit(42)");
        assert!(error.to_string().contains("Exit"), "{error}");
    }

    #[test]
    fn readonly_tables_reject_mutation() {
        for (source, needle) in [
            ("SetName('x')\nDirection.Forward = 'Sideways'", "read-only"),
            ("SetName('x')\nKey.W = 'Q'", "read-only"),
            ("SetName('x')\nPattern.Length = 99", "read-only"),
            ("SetName('x')\nPattern.Iteration = 5", "read-only"),
        ] {
            let error = expect_err(source);
            assert!(
                error.to_string().contains(needle),
                "expected {needle:?} for {source:?}, got {error}"
            );
        }
    }

    #[test]
    fn query_state_and_setting_read_context_and_settings_defaults() {
        let source = r#"
            SetName("Query")
            assert(QueryState("networking.boostNumber") == 7, "boost")
            assert(QueryState("player.inventory[0].name") == "honey", "inventory")
            assert(QueryState("player.inventory[1].name") == "pollen", "inventory second")
            assert(QueryState("missing.path") == nil, "missing state")
            assert(QuerySetting("speed") == 2.5, "runtime setting")
            assert(QuerySetting("position") == "center", "settings default")
            assert(QuerySetting("nested.value") == true, "nested setting")
            assert(QuerySetting("absent") == nil, "missing setting")
            local pattern = QuerySetting("position")
            Status(tostring(pattern) .. ":" .. tostring(Pattern.Iteration) .. ":" .. tostring(Pattern.Interrupt))
        "#;
        let mut context = LuaPatternContext {
            iteration: 2,
            interrupt: true,
            ..LuaPatternContext::default()
        };
        context
            .state
            .insert("networking".to_owned(), json!({"boostNumber": 7}));
        context.state.insert(
            "player".to_owned(),
            json!({"inventory": [{"name": "honey"}, {"name": "pollen"}]}),
        );
        context.settings.insert("speed".to_owned(), json!(2.5));
        context
            .settings
            .insert("nested".to_owned(), json!({"value": true}));

        let source_with_settings = format!("-- @Settings {{\"position\": \"center\"}}\n{source}");
        let (meta, steps) =
            LuaSandbox::compile_and_expand(&source_with_settings, &context, LuaBudget::default())
                .unwrap();
        assert_eq!(meta.settings, Some(json!({"position": "center"})));
        assert_eq!(
            steps,
            vec![FlatStep::Status {
                message: "center:2:true".to_owned()
            }]
        );
    }

    #[test]
    fn context_seeds_pattern_metadata_and_values() {
        let context = LuaPatternContext {
            length: 16.0,
            width: 8.0,
            repetitions: 4,
            alignment: 6.0,
            iteration: 3,
            interrupt: false,
            ..LuaPatternContext::default()
        };
        let source = r#"
            SetName("Context Seed")
            assert(Pattern.Length == 16, "length")
            assert(Pattern.Width == 8, "width")
            assert(Pattern.Repetitions == 4, "reps")
            assert(Pattern.Alignment == 6, "align")
            assert(Pattern.Iteration == 3, "iteration")
            assert(Pattern.Interrupt == false, "interrupt")
            Status("seeded")
        "#;
        let (meta, steps) =
            LuaSandbox::compile_and_expand(source, &context, LuaBudget::default()).unwrap();
        assert_eq!(meta.length, 16.0);
        assert_eq!(meta.width, 8.0);
        assert_eq!(meta.repetitions, 4);
        assert_eq!(meta.alignment, 6.0);
        assert_eq!(steps.len(), 1);
    }

    #[test]
    fn settings_comment_extraction_single_line() {
        let source = r#"
            -- Pine Tree gather pattern
            -- @Settings {"position": "bottom-left", "yaw": 0, "length": 24, "backpackPercent": 85}
            SetName("Pine")
        "#;
        let settings = extract_settings_comment(source).unwrap().unwrap();
        assert_eq!(settings["position"], "bottom-left");
        assert_eq!(settings["yaw"], 0);
        assert_eq!(settings["length"], 24);
        assert_eq!(settings["backpackPercent"], 85);
    }

    #[test]
    fn settings_comment_extraction_multiline_block_comment() {
        let source = r#"
            --[[
            -- @Settings {
            --   "yaw": 2,
            --   "position": "top-right",
            --   "nested": {"list": [1, 2, 3]}
            -- }
            ]]
            SetName("Multi")
        "#;
        let settings = extract_settings_comment(source).unwrap().unwrap();
        assert_eq!(settings["yaw"], 2);
        assert_eq!(settings["position"], "top-right");
        assert_eq!(settings["nested"]["list"], json!([1, 2, 3]));
    }

    #[test]
    fn settings_comment_absent_returns_none() {
        assert_eq!(
            extract_settings_comment("SetName('No Settings')\n-- just a comment").unwrap(),
            None
        );
    }

    #[test]
    fn settings_comment_invalid_json_is_rejected() {
        let error = extract_settings_comment("-- @Settings {not json}\nSetName('x')").unwrap_err();
        assert!(error.to_string().contains("@Settings"), "{error}");
        let error = extract_settings_comment("-- @Settings\nSetName('x')").unwrap_err();
        assert!(error.to_string().contains("@Settings"), "{error}");
        let error = extract_settings_comment("-- @Settings [1,2,3]\nSetName('x')").unwrap_err();
        assert!(error.to_string().contains("JSON object"), "{error}");
    }

    #[test]
    fn settings_text_inside_string_literal_is_not_metadata() {
        let source = "SetName('x')\nStatus('-- @Settings {\"a\": 1}')";
        assert_eq!(extract_settings_comment(source).unwrap(), None);
    }

    #[test]
    fn syntax_error_is_reported_as_lua_error() {
        let error = expect_err("SetName('broken'\n");
        assert!(matches!(error, ScriptError::Lua(_)), "{error:?}");
        assert!(error.to_string().contains("syntax"), "{error}");
    }

    #[test]
    fn check_pattern_returns_metadata_for_valid_source() {
        let meta = LuaSandbox::check_pattern(
            "-- @Settings {\"yaw\": 1}\nSetName('Checked')\nSetLength(6)\nWalk(Direction.Forward, 4)",
        )
        .unwrap();
        assert_eq!(meta.name, "Checked");
        assert_eq!(meta.length, 6.0);
        assert_eq!(meta.settings, Some(json!({"yaw": 1})));
        assert!(meta.source_path.is_none());
    }

    #[test]
    fn check_pattern_rejects_disallowed_source() {
        let error = LuaSandbox::check_pattern("os.execute('whoami')").unwrap_err();
        assert!(error.to_string().contains("os"), "{error}");
    }

    #[test]
    fn deterministic_random_seed_is_reproducible() {
        let source = r#"
            SetName("Random")
            local a = math.random(1, 1000000)
            local b = math.random(1, 1000000)
            Status(tostring(a) .. ":" .. tostring(b))
        "#;
        let (_, first) = expand(source).unwrap();
        let (_, second) = expand(source).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn flat_step_serde_round_trip() {
        let steps = vec![
            FlatStep::Walk {
                direction: "Forward+Right".to_owned(),
                studs: 12.5,
            },
            FlatStep::SetPitch { pitch: 15.0 },
            FlatStep::Parachute,
            FlatStep::KeyPress {
                key: "E".to_owned(),
                hold_ms: 40,
            },
        ];
        let json = serde_json::to_string(&steps).unwrap();
        let decoded: Vec<FlatStep> = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, steps);
        assert!(json.contains("\"op\":\"walk\""));
    }
}
