//! Preset management and secret redaction.
//!
//! Presets can be exported as sanitized YAML: Discord webhook URLs, Roblox
//! private server links, bearer tokens, and other credential-like fields are
//! replaced with [`REDACTED_PLACEHOLDER`].

use crate::config::{PresetConfig, REDACTED_PLACEHOLDER};
use crate::error::CoreError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub use crate::config::REDACTED_PLACEHOLDER as REDACTED;

/// Key fragments (case-insensitive substring or exact match) whose values are
/// scrubbed by [`redact_secrets`].
pub const SECRET_KEY_PATTERNS: &[&str] = &[
    "token",
    "webhook",
    "webhook_url",
    "private_server_link",
    "secret",
    "password",
    "api_key",
    "bearer",
    "join_code",
    "auth",
];

/// Returns true when a JSON object key should be redacted.
pub fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SECRET_KEY_PATTERNS
        .iter()
        .any(|pattern| lower == *pattern || lower.contains(pattern))
}

/// Recursively replace values under secret-looking keys with
/// [`REDACTED_PLACEHOLDER`] and scrub secret substrings from string values.
pub fn redact_secrets(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if is_secret_key(key) {
                    // Booleans, numbers, and null cannot carry secret strings;
                    // preserving them keeps flags like `gather_tokens` valid.
                    if !matches!(child, Value::Bool(_) | Value::Number(_) | Value::Null) {
                        *child = Value::String(REDACTED_PLACEHOLDER.to_owned());
                    }
                } else {
                    redact_secrets(child);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_secrets(item);
            }
        }
        Value::String(text) => {
            let redacted = redact_string_secrets(text);
            if redacted != *text {
                *text = redacted;
            }
        }
        _ => {}
    }
}

fn is_url_delimiter(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '"' | '\'' | '<' | '>' | ')' | ']' | '}' | ',' | ';' | '`'
        )
}

fn redact_discord_webhooks(input: &str) -> String {
    const MARKERS: &[&str] = &["discord.com/api/webhooks/", "discordapp.com/api/webhooks/"];
    let lower = input.to_ascii_lowercase();
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while cursor < input.len() {
        let next = MARKERS
            .iter()
            .filter_map(|marker| lower[cursor..].find(marker).map(|pos| cursor + pos))
            .min();
        let Some(marker_start) = next else {
            output.push_str(&input[cursor..]);
            break;
        };
        let mut start = marker_start;
        let scheme_pos = ["https://", "http://"]
            .iter()
            .filter_map(|scheme| {
                lower[cursor..marker_start]
                    .rfind(scheme)
                    .map(|relative| cursor + relative)
            })
            .max();
        if let Some(pos) = scheme_pos {
            let between = &input[pos..marker_start];
            if !between.chars().any(is_url_delimiter) {
                start = pos;
            }
        }
        output.push_str(&input[cursor..start]);
        output.push_str(REDACTED_PLACEHOLDER);
        let mut end = marker_start;
        while end < input.len() {
            let ch = input[end..].chars().next().unwrap_or('\0');
            if is_url_delimiter(ch) {
                break;
            }
            end += ch.len_utf8();
        }
        cursor = end.max(marker_start + 1);
    }
    output
}

fn redact_query_param(input: &str, param: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let param_lower = param.to_ascii_lowercase();
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while cursor < input.len() {
        let Some(relative) = lower[cursor..].find(&param_lower) else {
            output.push_str(&input[cursor..]);
            break;
        };
        let pos = cursor + relative;
        let after_name = pos + param_lower.len();
        let prev_ok = input[..pos]
            .chars()
            .next_back()
            .map_or(true, |ch| !(ch.is_ascii_alphanumeric() || ch == '_'));
        if !prev_ok || after_name >= input.len() || input.as_bytes()[after_name] != b'=' {
            let advance = pos + 1;
            output.push_str(&input[cursor..advance]);
            cursor = advance;
            continue;
        }
        let value_start = after_name + 1;
        if input[value_start..].starts_with(REDACTED_PLACEHOLDER) {
            let redacted_end = value_start + REDACTED_PLACEHOLDER.len();
            output.push_str(&input[cursor..redacted_end]);
            cursor = redacted_end;
            continue;
        }
        let mut value_end = value_start;
        while value_end < input.len() {
            let ch = input[value_end..].chars().next().unwrap_or('\0');
            if is_url_delimiter(ch) || matches!(ch, '&' | '#' | '?' | '=' | '[' | ']' | '{' | '}') {
                break;
            }
            value_end += ch.len_utf8();
        }
        output.push_str(&input[cursor..value_start]);
        if value_end > value_start {
            output.push_str(REDACTED_PLACEHOLDER);
            cursor = value_end;
        } else {
            cursor = value_start;
        }
    }
    output
}

fn redact_bearer_tokens(input: &str) -> String {
    const MARKER: &str = "bearer";
    let lower = input.to_ascii_lowercase();
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while cursor < input.len() {
        let Some(relative) = lower[cursor..].find(MARKER) else {
            output.push_str(&input[cursor..]);
            break;
        };
        let pos = cursor + relative;
        let after = pos + MARKER.len();
        let prev_ok = input[..pos]
            .chars()
            .next_back()
            .map_or(true, |ch| !(ch.is_ascii_alphanumeric() || ch == '_'));
        let next_ok = input[after..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace);
        if !prev_ok || !next_ok {
            let advance = pos + 1;
            output.push_str(&input[cursor..advance]);
            cursor = advance;
            continue;
        }
        let mut token_start = after;
        while token_start < input.len() {
            let ch = input[token_start..].chars().next().unwrap_or('\0');
            if ch.is_whitespace() {
                token_start += ch.len_utf8();
            } else {
                break;
            }
        }
        if token_start >= input.len() {
            output.push_str(&input[cursor..]);
            break;
        }
        if input[token_start..].starts_with(REDACTED_PLACEHOLDER) {
            let redacted_end = token_start + REDACTED_PLACEHOLDER.len();
            output.push_str(&input[cursor..redacted_end]);
            cursor = redacted_end;
            continue;
        }
        let mut token_end = token_start;
        while token_end < input.len() {
            let ch = input[token_end..].chars().next().unwrap_or('\0');
            if ch.is_whitespace()
                || matches!(
                    ch,
                    '"' | '\'' | ',' | ';' | ')' | '}' | ']' | '`' | '<' | '>'
                )
            {
                break;
            }
            token_end += ch.len_utf8();
        }
        output.push_str(&input[cursor..token_start]);
        output.push_str(REDACTED_PLACEHOLDER);
        cursor = token_end;
    }
    output
}

fn redact_roblosecurity(input: &str) -> String {
    const MARKER: &str = "roblosecurity";
    let lower = input.to_ascii_lowercase();
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while cursor < input.len() {
        let Some(relative) = lower[cursor..].find(MARKER) else {
            output.push_str(&input[cursor..]);
            break;
        };
        let pos = cursor + relative;
        let after = pos + MARKER.len();
        let prev_ok = input[..pos]
            .chars()
            .next_back()
            .map_or(true, |ch| !(ch.is_ascii_alphanumeric() || ch == '_'));
        if !prev_ok {
            let advance = pos + 1;
            output.push_str(&input[cursor..advance]);
            cursor = advance;
            continue;
        }
        let mut equals_pos = after;
        while equals_pos < input.len() {
            let ch = input[equals_pos..].chars().next().unwrap_or('\0');
            if ch.is_whitespace() {
                equals_pos += ch.len_utf8();
            } else {
                break;
            }
        }
        if equals_pos >= input.len() || input.as_bytes()[equals_pos] != b'=' {
            let advance = pos + 1;
            output.push_str(&input[cursor..advance]);
            cursor = advance;
            continue;
        }
        let value_start = equals_pos + 1;
        if input[value_start..].starts_with(REDACTED_PLACEHOLDER) {
            let redacted_end = value_start + REDACTED_PLACEHOLDER.len();
            output.push_str(&input[cursor..redacted_end]);
            cursor = redacted_end;
            continue;
        }
        let mut value_end = value_start;
        while value_end < input.len() {
            let ch = input[value_end..].chars().next().unwrap_or('\0');
            if is_url_delimiter(ch) {
                break;
            }
            value_end += ch.len_utf8();
        }
        output.push_str(&input[cursor..value_start]);
        if value_end > value_start {
            output.push_str(REDACTED_PLACEHOLDER);
            cursor = value_end;
        } else {
            cursor = value_start;
        }
    }
    output
}

/// Redact secret substrings from free-form text (logs, error messages,
/// diagnostic strings): Discord webhook URLs, bearer tokens, Roblox
/// `.ROBLOSECURITY` cookies, and `privateServerLinkCode` query parameters.
pub fn redact_string_secrets(input: &str) -> String {
    let mut output = redact_discord_webhooks(input);
    output = redact_query_param(&output, "privateServerLinkCode");
    output = redact_roblosecurity(&output);
    redact_bearer_tokens(&output)
}

/// Serialize a preset as sanitized YAML with all secret fields and strings
/// redacted. The result can be re-imported with [`import_preset_yaml`].
pub fn export_sanitized_preset(preset: &PresetConfig) -> Result<String, CoreError> {
    let mut value = serde_json::to_value(preset)
        .map_err(|error| CoreError::Config(format!("failed to serialize preset: {error}")))?;
    redact_secrets(&mut value);
    let yaml = serde_yaml::to_string(&value)?;
    Ok(yaml)
}

/// Parse and validate a preset YAML document imported by a user.
pub fn import_preset_yaml(yaml: &str) -> Result<PresetConfig, CoreError> {
    let preset: PresetConfig = serde_yaml::from_str(yaml)?;
    preset.validate()?;
    Ok(preset)
}

/// Validate a preset name for use as a map key and path bracket key.
pub fn validate_preset_name(name: &str) -> Result<(), CoreError> {
    if name.trim().is_empty() || name != name.trim() {
        return Err(CoreError::Validation(
            "preset name must be non-empty without leading/trailing whitespace".to_owned(),
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(CoreError::Validation(
            "preset name must not contain control characters".to_owned(),
        ));
    }
    if name.contains(['[', ']']) {
        return Err(CoreError::Validation(
            "preset name must not contain '[' or ']'".to_owned(),
        ));
    }
    if name.chars().count() > 64 {
        return Err(CoreError::Validation(
            "preset name must be at most 64 characters".to_owned(),
        ));
    }
    Ok(())
}

/// Create a new preset. Refuses duplicates and invalid names/configs.
pub fn create_preset(
    presets: &mut BTreeMap<String, PresetConfig>,
    name: &str,
    preset: PresetConfig,
) -> Result<(), CoreError> {
    validate_preset_name(name)?;
    preset.validate()?;
    if presets.contains_key(name) {
        return Err(CoreError::Validation(format!(
            "preset {name:?} already exists"
        )));
    }
    presets.insert(name.to_owned(), preset);
    Ok(())
}

/// Duplicate an existing preset under a new name.
pub fn duplicate_preset(
    presets: &mut BTreeMap<String, PresetConfig>,
    source: &str,
    new_name: &str,
) -> Result<(), CoreError> {
    validate_preset_name(new_name)?;
    let source_preset = presets
        .get(source)
        .cloned()
        .ok_or_else(|| CoreError::Validation(format!("preset {source:?} not found")))?;
    if presets.contains_key(new_name) {
        return Err(CoreError::Validation(format!(
            "preset {new_name:?} already exists"
        )));
    }
    presets.insert(new_name.to_owned(), source_preset);
    Ok(())
}

/// Rename an existing preset. Refuses to overwrite another preset.
pub fn rename_preset(
    presets: &mut BTreeMap<String, PresetConfig>,
    old_name: &str,
    new_name: &str,
) -> Result<(), CoreError> {
    validate_preset_name(new_name)?;
    if !presets.contains_key(old_name) {
        return Err(CoreError::Validation(format!(
            "preset {old_name:?} not found"
        )));
    }
    if old_name == new_name {
        return Ok(());
    }
    if presets.contains_key(new_name) {
        return Err(CoreError::Validation(format!(
            "preset {new_name:?} already exists"
        )));
    }
    let preset = presets
        .remove(old_name)
        .ok_or_else(|| CoreError::Validation(format!("preset {old_name:?} not found")))?;
    presets.insert(new_name.to_owned(), preset);
    Ok(())
}

/// Delete a preset.
///
/// Refuses to delete the last remaining preset, and refuses to delete the
/// active default preset unless a valid `replacement` preset is supplied.
pub fn delete_preset(
    presets: &mut BTreeMap<String, PresetConfig>,
    active_default: &str,
    name: &str,
    replacement: Option<&str>,
) -> Result<(), CoreError> {
    if !presets.contains_key(name) {
        return Err(CoreError::Validation(format!("preset {name:?} not found")));
    }
    if presets.len() <= 1 {
        return Err(CoreError::Validation(
            "cannot delete the last remaining preset".to_owned(),
        ));
    }
    if let Some(replacement) = replacement {
        if replacement == name {
            return Err(CoreError::Validation(
                "replacement preset must differ from the deleted preset".to_owned(),
            ));
        }
        if !presets.contains_key(replacement) {
            return Err(CoreError::Validation(format!(
                "replacement preset {replacement:?} not found"
            )));
        }
    } else if name == active_default {
        return Err(CoreError::Validation(format!(
            "cannot delete active default preset {name:?} without a replacement"
        )));
    }
    presets.remove(name);
    Ok(())
}

/// Preset library bundling the preset map and the active default selection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PresetLibrary {
    pub active_default: String,
    pub presets: BTreeMap<String, PresetConfig>,
}

impl Default for PresetLibrary {
    fn default() -> Self {
        let mut presets = BTreeMap::new();
        presets.insert("Default".to_owned(), PresetConfig::default());
        Self {
            active_default: "Default".to_owned(),
            presets,
        }
    }
}

impl PresetLibrary {
    /// Create a library with a single `Default` preset.
    pub fn new() -> Self {
        Self::default()
    }

    /// Validate the active default and every preset in the library.
    pub fn validate(&self) -> Result<(), CoreError> {
        validate_preset_name(&self.active_default)?;
        if !self.presets.contains_key(&self.active_default) {
            return Err(CoreError::Validation(format!(
                "active default preset {:?} is not present",
                self.active_default
            )));
        }
        for (name, preset) in &self.presets {
            validate_preset_name(name)?;
            preset
                .validate()
                .map_err(|error| CoreError::Validation(format!("preset {name:?}: {error}")))?;
        }
        Ok(())
    }

    /// Get a preset by name.
    pub fn get(&self, name: &str) -> Option<&PresetConfig> {
        self.presets.get(name)
    }

    /// Get the active default preset.
    pub fn active(&self) -> Option<&PresetConfig> {
        self.presets.get(&self.active_default)
    }

    /// Set the active default preset.
    pub fn set_active_default(&mut self, name: &str) -> Result<(), CoreError> {
        validate_preset_name(name)?;
        if !self.presets.contains_key(name) {
            return Err(CoreError::Validation(format!("preset {name:?} not found")));
        }
        self.active_default = name.to_owned();
        Ok(())
    }

    /// Create a new preset.
    pub fn create(&mut self, name: &str, preset: PresetConfig) -> Result<(), CoreError> {
        create_preset(&mut self.presets, name, preset)
    }

    /// Duplicate an existing preset.
    pub fn duplicate(&mut self, source: &str, new_name: &str) -> Result<(), CoreError> {
        duplicate_preset(&mut self.presets, source, new_name)
    }

    /// Rename a preset, updating the active default when needed.
    pub fn rename(&mut self, old_name: &str, new_name: &str) -> Result<(), CoreError> {
        rename_preset(&mut self.presets, old_name, new_name)?;
        if self.active_default == old_name {
            self.active_default = new_name.to_owned();
        }
        Ok(())
    }

    /// Delete a preset, refusing to remove the last preset or the active
    /// default without a replacement.
    pub fn delete(&mut self, name: &str, replacement: Option<&str>) -> Result<(), CoreError> {
        delete_preset(&mut self.presets, &self.active_default, name, replacement)?;
        if self.active_default == name {
            if let Some(replacement) = replacement {
                self.active_default = replacement.to_owned();
            }
        }
        Ok(())
    }

    /// Export a sanitized preset by name.
    pub fn export_sanitized(&self, name: &str) -> Result<String, CoreError> {
        let preset = self
            .get(name)
            .ok_or_else(|| CoreError::Validation(format!("preset {name:?} not found")))?;
        export_sanitized_preset(preset)
    }

    /// Import a preset YAML document and store it under `name`.
    pub fn import(&mut self, name: &str, yaml: &str) -> Result<(), CoreError> {
        let preset = import_preset_yaml(yaml)?;
        self.create(name, preset)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;
    use serde_json::json;

    #[test]
    fn secret_key_detection_is_case_insensitive_and_substring_based() {
        for key in [
            "token",
            "webhook",
            "webhook_url",
            "webhookUrl",
            "private_server_link",
            "secret",
            "password",
            "api_key",
            "bearer",
            "join_code",
            "auth",
            "Authorization",
            "Session_Token",
            "DiscordWebhookUrl",
        ] {
            assert!(is_secret_key(key), "expected secret key: {key}");
        }
        for key in ["name", "preset", "hive_color", "theme", "allowed_user_ids"] {
            assert!(!is_secret_key(key), "expected non-secret key: {key}");
        }
    }

    #[test]
    fn redact_secrets_walks_nested_objects_and_arrays() {
        let mut value = json!({
            "name": "Red",
            "gather": { "hive_color": "red" },
            "join": {
                "private_server_link": "https://www.roblox.com/games/1?privateServerLinkCode=TOPSECRET",
                "fallback_to_public_server": true
            },
            "discord": {
                "webhook_url": "https://discord.com/api/webhooks/123/abc",
                "allowed_user_ids": ["111", "222"]
            },
            "accounts": [
                { "name": "Main", "token": "tok-123", "api_key": "key-456" },
                { "name": "Alt", "Password": "hunter2" }
            ],
            "note": "run with Authorization: Bearer super-secret-token",
            "secret_blob": { "nested": true },
            "bearer": "abc.def.ghi",
            "join_code": "JOIN123"
        });
        redact_secrets(&mut value);
        assert_eq!(value["name"], json!("Red"));
        assert_eq!(value["gather"]["hive_color"], json!("red"));
        assert_eq!(value["join"]["fallback_to_public_server"], json!(true));
        assert_eq!(
            value["join"]["private_server_link"],
            json!(REDACTED_PLACEHOLDER)
        );
        assert_eq!(value["discord"]["webhook_url"], json!(REDACTED_PLACEHOLDER));
        assert_eq!(value["discord"]["allowed_user_ids"], json!(["111", "222"]));
        assert_eq!(value["accounts"][0]["token"], json!(REDACTED_PLACEHOLDER));
        assert_eq!(value["accounts"][0]["api_key"], json!(REDACTED_PLACEHOLDER));
        assert_eq!(value["accounts"][0]["name"], json!("Main"));
        assert_eq!(
            value["accounts"][1]["Password"],
            json!(REDACTED_PLACEHOLDER)
        );
        assert_eq!(value["secret_blob"], json!(REDACTED_PLACEHOLDER));
        assert_eq!(value["bearer"], json!(REDACTED_PLACEHOLDER));
        assert_eq!(value["join_code"], json!(REDACTED_PLACEHOLDER));
        let note = value["note"].as_str().unwrap();
        assert!(note.contains("Bearer [REDACTED]"));
        assert!(!note.contains("super-secret-token"));
    }

    #[test]
    fn redact_string_secrets_handles_webhooks_bearer_links_and_cookies() {
        let webhook = "report: https://discord.com/api/webhooks/123456789/abcdefTOKEN done";
        let redacted = redact_string_secrets(webhook);
        assert_eq!(redacted, "report: [REDACTED] done");

        let subdomain = "https://ptb.discord.com/api/webhooks/999/xyzSECRET?wait=true";
        let redacted = redact_string_secrets(subdomain);
        assert!(!redacted.contains("xyzSECRET"));
        assert!(!redacted.contains("999"));
        assert!(redacted.contains(REDACTED_PLACEHOLDER));

        let old = "https://discordapp.com/api/webhooks/1/oldsecret";
        assert_eq!(redact_string_secrets(old), REDACTED_PLACEHOLDER);

        let bearer = "Authorization: Bearer eyJhbGciOi.payloadSECRET.signature";
        let redacted = redact_string_secrets(bearer);
        assert_eq!(redacted, "Authorization: Bearer [REDACTED]");
        assert!(!redacted.contains("payloadSECRET"));

        let link = "https://www.roblox.com/games/123?privateServerLinkCode=ABC123SECRET&foo=bar";
        let redacted = redact_string_secrets(link);
        assert_eq!(
            redacted,
            "https://www.roblox.com/games/123?privateServerLinkCode=[REDACTED]&foo=bar"
        );
        assert!(!redacted.contains("ABC123SECRET"));

        let cookie = "Cookie: .ROBLOSECURITY=evil-cookie-value; path=/";
        let redacted = redact_string_secrets(cookie);
        assert!(redacted.contains(".ROBLOSECURITY=[REDACTED]"));
        assert!(!redacted.contains("evil-cookie-value"));

        let plain = "ordinary diagnostic text with no credentials";
        assert_eq!(redact_string_secrets(plain), plain);

        // Idempotent across repeated passes.
        let once = redact_string_secrets(&format!("{webhook} | {bearer} | {link} | {cookie}"));
        assert_eq!(redact_string_secrets(&once), once);
    }

    #[test]
    fn sanitized_preset_export_redacts_and_reimports() {
        let mut preset = PresetConfig::default();
        preset.join.private_server_link =
            "https://www.roblox.com/games/1?privateServerLinkCode=PRIVATE-SECRET".into();
        preset.discord.webhook_url = "https://discord.com/api/webhooks/123/WEBHOOK-SECRET".into();
        preset.discord.enabled = true;
        preset.gather.hive = crate::model::HiveColor::Red;

        let exported = export_sanitized_preset(&preset).unwrap();
        assert!(!exported.contains("PRIVATE-SECRET"));
        assert!(!exported.contains("WEBHOOK-SECRET"));
        assert!(!exported.contains("discord.com/api/webhooks"));
        assert!(exported.contains(REDACTED_PLACEHOLDER));

        let imported = import_preset_yaml(&exported).unwrap();
        assert_eq!(imported.join.private_server_link, REDACTED_PLACEHOLDER);
        assert_eq!(imported.discord.webhook_url, REDACTED_PLACEHOLDER);
        assert_eq!(imported.gather.hive, crate::model::HiveColor::Red);
        assert!(imported.discord.enabled);
        assert!(imported.join.fallback_to_public_server);

        assert!(import_preset_yaml("gather: [broken").is_err());
        assert!(import_preset_yaml("unknown_section: true").is_err());
        assert!(import_preset_yaml("gather:\n  mode: invalid\n").is_err());
    }

    #[test]
    fn preset_crud_enforces_uniqueness_last_preset_and_active_replacement() {
        let mut library = PresetLibrary::new();
        assert_eq!(library.active_default, "Default");
        assert!(library.get("Default").is_some());
        assert!(library.validate().is_ok());

        let mut blue = PresetConfig::default();
        blue.gather.hive = crate::model::HiveColor::Blue;
        library.create("Blue", blue.clone()).unwrap();
        assert_eq!(library.get("Blue"), Some(&blue));
        assert!(library.create("Blue", PresetConfig::default()).is_err());
        assert!(library.create("", PresetConfig::default()).is_err());
        assert!(library.create("bad[", PresetConfig::default()).is_err());

        library.duplicate("Blue", "Blue Copy").unwrap();
        assert_eq!(library.get("Blue Copy"), Some(&blue));
        assert!(library.duplicate("Missing", "Other").is_err());
        assert!(library.duplicate("Blue", "Blue Copy").is_err());

        library.set_active_default("Blue").unwrap();
        assert_eq!(library.active_default, "Blue");
        library.rename("Blue", "Azure").unwrap();
        assert_eq!(library.active_default, "Azure");
        assert!(library.get("Blue").is_none());
        assert_eq!(library.get("Azure"), Some(&blue));
        assert!(library.rename("Azure", "Blue Copy").is_err());
        assert!(library.rename("Missing", "New").is_err());

        // Deleting a non-active preset without replacement is allowed.
        library.delete("Blue Copy", None).unwrap();
        assert!(library.get("Blue Copy").is_none());

        // Refuses deletion of the active default without a replacement.
        let err = library.delete("Azure", None).unwrap_err();
        assert!(err.to_string().contains("replacement"));
        // Refuses unknown replacements.
        assert!(library.delete("Azure", Some("Missing")).is_err());
        // Cannot delete itself as replacement.
        assert!(library.delete("Azure", Some("Azure")).is_err());

        library.create("Second", PresetConfig::default()).unwrap();
        library.delete("Azure", Some("Second")).unwrap();
        assert_eq!(library.active_default, "Second");
        assert!(library.get("Azure").is_none());

        // Export and import through the library.
        let exported = library.export_sanitized("Second").unwrap();
        library.import("Imported", &exported).unwrap();
        assert!(library.get("Imported").is_some());
        assert!(library.export_sanitized("Missing").is_err());
        library.delete("Imported", None).unwrap();

        // Deleting the remaining non-active preset leaves the active default.
        library.delete("Default", None).unwrap();
        assert!(library.get("Default").is_none());

        // Cannot delete the last preset.
        let err = library.delete("Second", None).unwrap_err();
        assert!(err.to_string().contains("last"));
        assert_eq!(library.presets.len(), 1);
    }

    #[test]
    fn direct_crud_helpers_work_on_plain_maps() {
        let mut presets = BTreeMap::new();
        create_preset(&mut presets, "Default", PresetConfig::default()).unwrap();
        create_preset(&mut presets, "Alt", PresetConfig::default()).unwrap();
        duplicate_preset(&mut presets, "Default", "Copy").unwrap();
        rename_preset(&mut presets, "Copy", "Renamed").unwrap();
        assert!(presets.contains_key("Renamed"));
        assert!(delete_preset(&mut presets, "Default", "Renamed", None).is_ok());
        assert!(delete_preset(&mut presets, "Default", "Alt", None).is_ok());
        assert!(delete_preset(&mut presets, "Default", "Default", None).is_err());
    }
}
