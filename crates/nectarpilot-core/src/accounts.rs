//! Account and server records with strict credential-free validation.
//!
//! NectarPilot never stores Roblox passwords, OAuth tokens, cookies, or
//! hardware fingerprints. These types intentionally contain no such fields and
//! reject them during validation/deserialization.

use crate::error::CoreError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

/// Roles understood by the multi-account relay.
pub const RELAY_ROLES: &[&str] = &[
    "main", "search", "fuzzy", "passive", "tad", "alt", "rotator", "catcher",
];

/// Key fragments that must never appear inside persisted account/server data.
pub const FORBIDDEN_CREDENTIAL_KEY_FRAGMENTS: &[&str] = &[
    "password",
    "passwd",
    "oauth",
    "token",
    "hwid",
    "hardware_id",
    "device_fingerprint",
    "fingerprint",
    "cookie",
    "roblosecurity",
    "secret",
];

/// One configured macro account. Contains no credentials of any kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AccountRecord {
    pub name: String,
    pub preset: String,
    pub server_id: String,
    /// Short-lived private-server link code (never a password/OAuth token).
    pub link_code: String,
    pub invalid: bool,
    pub window_config_id: String,
}

impl Default for AccountRecord {
    fn default() -> Self {
        Self {
            name: String::new(),
            preset: "Default".to_owned(),
            server_id: String::new(),
            link_code: String::new(),
            invalid: false,
            window_config_id: String::new(),
        }
    }
}

/// Map an account to a preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PresetBinding {
    pub account: String,
    pub preset: String,
}

impl Default for PresetBinding {
    fn default() -> Self {
        Self {
            account: String::new(),
            preset: "Default".to_owned(),
        }
    }
}

/// One known relay/server endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerRecord {
    pub address: String,
    pub identity: String,
    pub user_id: String,
    pub role: String,
    pub instance: String,
    pub join_link: String,
    pub status: String,
}

impl Default for ServerRecord {
    fn default() -> Self {
        Self {
            address: String::new(),
            identity: String::new(),
            user_id: String::new(),
            role: "alt".to_owned(),
            instance: String::new(),
            join_link: String::new(),
            status: "unknown".to_owned(),
        }
    }
}

/// On-disk account database (`accounts.yaml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct AccountDatabase {
    pub accounts: Vec<AccountRecord>,
    pub servers: Vec<ServerRecord>,
    pub preset_bindings: Vec<PresetBinding>,
}

impl AccountDatabase {
    /// Empty database.
    pub fn new() -> Self {
        Self::default()
    }

    /// Validate every account, server, and preset binding.
    pub fn validate(&self) -> Result<(), CoreError> {
        let mut names = BTreeSet::new();
        for account in &self.accounts {
            validate_account_record(account)?;
            if !names.insert(account.name.clone()) {
                return Err(CoreError::Validation(format!(
                    "duplicate account name {:?}",
                    account.name
                )));
            }
        }
        let mut addresses = BTreeSet::new();
        for server in &self.servers {
            validate_server_record(server)?;
            if !addresses.insert(server.address.clone()) {
                return Err(CoreError::Validation(format!(
                    "duplicate server address {:?}",
                    server.address
                )));
            }
        }
        let mut bound_accounts = BTreeSet::new();
        for binding in &self.preset_bindings {
            validate_preset_binding(binding)?;
            if !bound_accounts.insert(binding.account.clone()) {
                return Err(CoreError::Validation(format!(
                    "duplicate preset binding for account {:?}",
                    binding.account
                )));
            }
            if !names.contains(&binding.account) {
                return Err(CoreError::Validation(format!(
                    "preset binding references unknown account {:?}",
                    binding.account
                )));
            }
        }
        Ok(())
    }

    /// Find an account by name.
    pub fn find_account(&self, name: &str) -> Option<&AccountRecord> {
        self.accounts.iter().find(|account| account.name == name)
    }

    /// Find the preset bound to an account, if any.
    pub fn preset_for(&self, account: &str) -> Option<&str> {
        self.preset_bindings
            .iter()
            .find(|binding| binding.account == account)
            .map(|binding| binding.preset.as_str())
            .or_else(|| {
                self.find_account(account)
                    .map(|record| record.preset.as_str())
            })
    }

    /// Parse and validate a JSON document, rejecting credential-bearing keys.
    pub fn from_json_str(text: &str) -> Result<Self, CoreError> {
        let value: Value = serde_json::from_str(text).map_err(|error| {
            CoreError::Validation(format!("invalid account database JSON: {error}"))
        })?;
        Self::from_value(value)
    }

    /// Parse and validate a YAML document, rejecting credential-bearing keys.
    pub fn from_yaml_str(text: &str) -> Result<Self, CoreError> {
        let value: Value = serde_yaml::from_str(text)?;
        Self::from_value(value)
    }

    /// Validate a JSON value and deserialize it as an account database.
    pub fn from_value(value: Value) -> Result<Self, CoreError> {
        validate_no_forbidden_credential_fields(&value)?;
        let database: Self = serde_json::from_value(value)
            .map_err(|error| CoreError::Validation(format!("invalid account database: {error}")))?;
        database.validate()?;
        Ok(database)
    }
}

/// Validate an account name: non-empty, trimmed, no control characters.
pub fn validate_account_name(name: &str) -> Result<(), CoreError> {
    if name.trim().is_empty() || name != name.trim() {
        return Err(CoreError::Validation(
            "account name must be non-empty without leading/trailing whitespace".to_owned(),
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(CoreError::Validation(
            "account name must not contain control characters".to_owned(),
        ));
    }
    if name.chars().count() > 64 {
        return Err(CoreError::Validation(
            "account name must be at most 64 characters".to_owned(),
        ));
    }
    Ok(())
}

/// Validate a single account record.
pub fn validate_account_record(record: &AccountRecord) -> Result<(), CoreError> {
    validate_account_name(&record.name)?;
    if record.preset.trim().is_empty() {
        return Err(CoreError::Validation(format!(
            "account {:?} needs a non-empty preset",
            record.name
        )));
    }
    if record
        .link_code
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(CoreError::Validation(format!(
            "account {:?} link_code must not contain whitespace or control characters",
            record.name
        )));
    }
    if record.link_code.chars().count() > 256 {
        return Err(CoreError::Validation(format!(
            "account {:?} link_code is too long",
            record.name
        )));
    }
    Ok(())
}

/// Validate a single server record.
pub fn validate_server_record(record: &ServerRecord) -> Result<(), CoreError> {
    if record.address.trim().is_empty()
        || record
            .address
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(CoreError::Validation(
            "server address must be non-empty without whitespace".to_owned(),
        ));
    }
    if record.identity.trim().is_empty() {
        return Err(CoreError::Validation(
            "server identity must not be empty".to_owned(),
        ));
    }
    if !RELAY_ROLES.contains(&record.role.as_str()) {
        return Err(CoreError::Validation(format!(
            "server role must be one of {RELAY_ROLES:?}"
        )));
    }
    if !record.join_link.is_empty() {
        let lower = record.join_link.to_ascii_lowercase();
        if !lower.starts_with("https://")
            || record
                .join_link
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control())
        {
            return Err(CoreError::Validation(
                "server join_link must be an https:// URL when set".to_owned(),
            ));
        }
    }
    if record.status.trim().is_empty() {
        return Err(CoreError::Validation(
            "server status must not be empty".to_owned(),
        ));
    }
    Ok(())
}

/// Validate a preset binding.
pub fn validate_preset_binding(binding: &PresetBinding) -> Result<(), CoreError> {
    if binding.account.trim().is_empty() || binding.preset.trim().is_empty() {
        return Err(CoreError::Validation(
            "preset binding needs non-empty account and preset names".to_owned(),
        ));
    }
    Ok(())
}

/// Recursively reject credential-like keys (passwords, OAuth tokens, HWID,
/// cookies, secrets) inside arbitrary JSON.
pub fn validate_no_forbidden_credential_fields(value: &Value) -> Result<(), CoreError> {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let lower = key.to_ascii_lowercase();
                if FORBIDDEN_CREDENTIAL_KEY_FRAGMENTS
                    .iter()
                    .any(|fragment| lower.contains(fragment))
                {
                    return Err(CoreError::Validation(format!(
                        "forbidden credential field {key:?} is not allowed in account records"
                    )));
                }
                validate_no_forbidden_credential_fields(child)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                validate_no_forbidden_credential_fields(item)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;
    use serde_json::json;

    fn sample_account(name: &str) -> AccountRecord {
        AccountRecord {
            name: name.into(),
            preset: "Default".into(),
            server_id: "main".into(),
            link_code: String::new(),
            invalid: false,
            window_config_id: "primary".into(),
        }
    }

    #[test]
    fn record_defaults_and_round_trip() {
        let mut database = AccountDatabase::new();
        assert!(database.validate().is_ok());
        database.accounts.push(sample_account("Main"));
        database.accounts.push(sample_account("Alt"));
        database.servers.push(ServerRecord {
            address: "127.0.0.1:39123".into(),
            identity: "alt1".into(),
            user_id: "123".into(),
            role: "alt".into(),
            instance: "inst".into(),
            join_link: "https://www.roblox.com/games/1".into(),
            status: "idle".into(),
        });
        database.preset_bindings.push(PresetBinding {
            account: "Main".into(),
            preset: "Red".into(),
        });
        database.validate().unwrap();
        assert_eq!(database.preset_for("Main"), Some("Red"));
        assert_eq!(database.preset_for("Alt"), Some("Default"));

        let yaml = serde_yaml::to_string(&database).unwrap();
        let parsed = AccountDatabase::from_yaml_str(&yaml).unwrap();
        assert_eq!(parsed, database);

        let json = serde_json::to_string(&database).unwrap();
        let parsed = AccountDatabase::from_json_str(&json).unwrap();
        assert_eq!(parsed, database);
    }

    #[test]
    fn credentials_and_hwid_are_rejected() {
        assert!(AccountDatabase::from_json_str(
            r#"{"accounts":[{"name":"Main","password":"hunter2"}]}"#
        )
        .is_err());
        assert!(AccountDatabase::from_json_str(
            r#"{"accounts":[{"name":"Main","oauth_token":"abc"}]}"#
        )
        .is_err());
        assert!(AccountDatabase::from_json_str(
            r#"{"accounts":[{"name":"Main","hwid":"machine-guid"}]}"#
        )
        .is_err());
        assert!(validate_no_forbidden_credential_fields(&json!({
            "accounts": [{ "name": "Main", "nested": { "Session_Token": "x" } }]
        }))
        .is_err());
        assert!(validate_no_forbidden_credential_fields(&json!({
            "accounts": [{ "name": "Main", "preset": "Default" }]
        }))
        .is_ok());

        let serialized = serde_json::to_string(&AccountDatabase::default()).unwrap();
        for forbidden in ["password", "token", "hwid", "oauth", "cookie"] {
            assert!(!serialized.to_ascii_lowercase().contains(forbidden));
        }
    }

    #[test]
    fn validation_rejects_bad_records() {
        assert!(validate_account_name("").is_err());
        assert!(validate_account_name(" Main").is_err());
        assert!(validate_account_name("Main\n").is_err());
        assert!(validate_account_record(&sample_account("Main")).is_ok());

        let mut record = sample_account("Main");
        record.preset = " ".into();
        assert!(validate_account_record(&record).is_err());
        let mut record = sample_account("Main");
        record.link_code = "has space".into();
        assert!(validate_account_record(&record).is_err());

        let mut database = AccountDatabase::new();
        database.accounts.push(sample_account("Dup"));
        database.accounts.push(sample_account("Dup"));
        assert!(database.validate().is_err());

        let mut database = AccountDatabase::new();
        database.accounts.push(sample_account("Main"));
        database.preset_bindings.push(PresetBinding {
            account: "Missing".into(),
            preset: "Default".into(),
        });
        assert!(database.validate().is_err());

        let mut server = ServerRecord::default();
        server.address = "127.0.0.1:1".into();
        server.identity = "alt".into();
        server.role = "boss".into();
        assert!(validate_server_record(&server).is_err());
        server.role = "rotator".into();
        assert!(validate_server_record(&server).is_ok());
        server.join_link = "http://example.com".into();
        assert!(validate_server_record(&server).is_err());
    }
}
