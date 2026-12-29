//! Atomic file persistence and corrupt-file quarantine.
//!
//! Writes always go through a sibling temporary file that is flushed with
//! `sync_all` and then renamed over the destination. Unparseable YAML/JSON
//! files are moved to `<filename>.corrupt-<unix_ts>` and the caller receives
//! `T::default()` plus the quarantine path.

use crate::error::CoreError;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Resolve the NectarPilot configuration directory.
///
/// Uses `directories::ProjectDirs::from("org", "nectarpilot", "NectarPilot")`
/// unless an explicit override is supplied, falling back to
/// `std::env::temp_dir().join("NectarPilot")` when no home/config directory is
/// available.
pub fn config_dir(override_dir: Option<&Path>) -> PathBuf {
    if let Some(dir) = override_dir {
        return dir.to_path_buf();
    }
    directories::ProjectDirs::from("org", "nectarpilot", "NectarPilot")
        .map(|dirs| dirs.config_dir().to_path_buf())
        .unwrap_or_else(|| std::env::temp_dir().join("NectarPilot"))
}

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn replace_file(temp: &Path, destination: &Path) -> std::io::Result<()> {
    match std::fs::rename(temp, destination) {
        Ok(()) => Ok(()),
        Err(first_error) => {
            #[cfg(windows)]
            {
                if destination.exists() {
                    std::fs::remove_file(destination)?;
                    return std::fs::rename(temp, destination);
                }
            }
            Err(first_error)
        }
    }
}

/// Atomically write `bytes` to `path`.
///
/// Creates parent directories, writes to a sibling
/// `<filename>.tmp-<pid>-<counter>`, calls `sync_all`, closes the file, and
/// renames it into place. On Windows an existing destination is replaced
/// cleanly (with a remove-and-rename fallback if direct replacement fails).
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| CoreError::Validation(format!("invalid file path: {}", path.display())))?;
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_name = format!("{file_name}.tmp-{}-{sequence}", std::process::id());
    let temp_path = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(&temp_name),
        _ => PathBuf::from(&temp_name),
    };

    let write_result: std::io::Result<()> = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)?;
        use std::io::Write;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        replace_file(&temp_path, path)
    })();

    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&temp_path);
        return Err(CoreError::Io(error));
    }
    Ok(())
}

/// Serialize `value` as YAML and write it atomically.
pub fn save_yaml<T: Serialize>(path: &Path, value: &T) -> Result<(), CoreError> {
    let text = serde_yaml::to_string(value)?;
    atomic_write(path, text.as_bytes())
}

/// Serialize `value` as pretty JSON (with trailing newline) and write it
/// atomically.
pub fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<(), CoreError> {
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| CoreError::Config(format!("failed to serialize JSON: {error}")))?;
    bytes.push(b'\n');
    atomic_write(path, &bytes)
}

fn quarantine_destination(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("config");
    let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let timestamp = unix_timestamp_secs();
    let mut candidate = parent.join(format!("{file_name}.corrupt-{timestamp}"));
    let mut suffix = 1u32;
    while candidate.exists() {
        candidate = parent.join(format!("{file_name}.corrupt-{timestamp}-{suffix}"));
        suffix += 1;
    }
    candidate
}

fn move_to_quarantine(path: &Path) -> Result<PathBuf, CoreError> {
    let destination = quarantine_destination(path);
    std::fs::rename(path, &destination)?;
    Ok(destination)
}

/// Load YAML from `path`. If the file is missing, returns `(T::default(), None)`.
/// If it is unreadable as UTF-8 or fails to deserialize, moves it to
/// `<filename>.corrupt-<unix_ts>` and returns `(T::default(), Some(path))`.
pub fn load_yaml_or_quarantine<T: DeserializeOwned + Default>(
    path: &Path,
) -> Result<(T, Option<PathBuf>), CoreError> {
    if !path.exists() {
        return Ok((T::default(), None));
    }
    let bytes = std::fs::read(path)?;
    let parsed = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| serde_yaml::from_str::<T>(text).ok());
    match parsed {
        Some(value) => Ok((value, None)),
        None => {
            let quarantined = move_to_quarantine(path)?;
            Ok((T::default(), Some(quarantined)))
        }
    }
}

/// Load JSON from `path`. Missing files yield `(T::default(), None)`; corrupt
/// files are quarantined to `<filename>.corrupt-<unix_ts>`.
pub fn load_json_or_quarantine<T: DeserializeOwned + Default>(
    path: &Path,
) -> Result<(T, Option<PathBuf>), CoreError> {
    if !path.exists() {
        return Ok((T::default(), None));
    }
    let bytes = std::fs::read(path)?;
    match serde_json::from_slice::<T>(&bytes) {
        Ok(value) => Ok((value, None)),
        Err(_) => {
            let quarantined = move_to_quarantine(path)?;
            Ok((T::default(), Some(quarantined)))
        }
    }
}

fn is_json_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.eq_ignore_ascii_case("json"))
        .unwrap_or(false)
}

/// Generic persisted value wrapping a path, the in-memory value, and the
/// quarantine path (if a corrupt file was recovered on load).
#[derive(Debug, Clone, PartialEq)]
pub struct FileStore<T> {
    pub path: PathBuf,
    pub value: T,
    pub quarantined: Option<PathBuf>,
}

impl<T: Default> FileStore<T> {
    /// Create an empty store bound to `path` using `T::default()`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            value: T::default(),
            quarantined: None,
        }
    }

    /// Create a store from an existing value.
    pub fn with_value(path: impl Into<PathBuf>, value: T) -> Self {
        Self {
            path: path.into(),
            value,
            quarantined: None,
        }
    }

    /// Replace the in-memory value.
    pub fn set_value(&mut self, value: T) {
        self.value = value;
    }

    /// Borrow the quarantine path produced by the last load, if any.
    pub fn quarantined_path(&self) -> Option<&Path> {
        self.quarantined.as_deref()
    }

    /// Take the quarantine path produced by the last load, if any.
    pub fn take_quarantine_path(&mut self) -> Option<PathBuf> {
        self.quarantined.take()
    }
}

impl<T: Serialize + DeserializeOwned + Default> FileStore<T> {
    /// Load using the format implied by the file extension (`.json` -> JSON,
    /// everything else -> YAML).
    pub fn load_or_quarantine(path: impl Into<PathBuf>) -> Result<Self, CoreError> {
        let path = path.into();
        if is_json_path(&path) {
            Self::load_json_or_quarantine(path)
        } else {
            Self::load_yaml_or_quarantine(path)
        }
    }

    /// Load YAML with corrupt-file quarantine.
    pub fn load_yaml_or_quarantine(path: impl Into<PathBuf>) -> Result<Self, CoreError> {
        let path = path.into();
        let (value, quarantined) = load_yaml_or_quarantine::<T>(&path)?;
        Ok(Self {
            path,
            value,
            quarantined,
        })
    }

    /// Load JSON with corrupt-file quarantine.
    pub fn load_json_or_quarantine(path: impl Into<PathBuf>) -> Result<Self, CoreError> {
        let path = path.into();
        let (value, quarantined) = load_json_or_quarantine::<T>(&path)?;
        Ok(Self {
            path,
            value,
            quarantined,
        })
    }

    /// Save using the format implied by the file extension (`.json` -> JSON,
    /// everything else -> YAML).
    pub fn save(&self) -> Result<(), CoreError> {
        if is_json_path(&self.path) {
            save_json(&self.path, &self.value)
        } else {
            save_yaml(&self.path, &self.value)
        }
    }

    /// Save as YAML atomically.
    pub fn save_yaml(&self) -> Result<(), CoreError> {
        save_yaml(&self.path, &self.value)
    }

    /// Save as JSON atomically.
    pub fn save_json(&self) -> Result<(), CoreError> {
        save_json(&self.path, &self.value)
    }

    /// Delete the backing file (if present) and reset to `T::default()`.
    /// Returns true when a file was removed.
    pub fn delete(&mut self) -> Result<bool, CoreError> {
        let existed = self.path.exists();
        if existed {
            std::fs::remove_file(&self.path)?;
        }
        self.value = T::default();
        self.quarantined = None;
        Ok(existed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};
    use std::sync::atomic::AtomicU64;

    static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
    #[serde(default, deny_unknown_fields)]
    struct Sample {
        name: String,
        count: u32,
    }

    fn temp_dir(label: &str) -> PathBuf {
        let sequence = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "nectarpilot-core-{label}-{}-{sequence}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cleanup(dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn config_dir_honours_override_and_has_a_default() {
        let override_path = Path::new("some-override-dir");
        assert_eq!(config_dir(Some(override_path)), override_path);
        let default_path = config_dir(None);
        assert!(!default_path.as_os_str().is_empty());
    }

    #[test]
    fn atomic_write_creates_parents_and_replaces_existing_file() {
        let dir = temp_dir("atomic");
        let path = dir.join("nested").join("settings.yaml");
        atomic_write(&path, b"first: true\n").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"first: true\n");

        atomic_write(&path, b"second: true\n").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second: true\n");

        let entries: Vec<String> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["settings.yaml".to_owned()]);
        cleanup(&dir);
    }

    #[test]
    fn yaml_and_json_round_trip_and_missing_returns_default() {
        let dir = temp_dir("roundtrip");
        let yaml_path = dir.join("sample.yaml");
        let json_path = dir.join("sample.json");

        let (missing, quarantine) = load_yaml_or_quarantine::<Sample>(&yaml_path).unwrap();
        assert_eq!(missing, Sample::default());
        assert!(quarantine.is_none());
        let (missing_json, quarantine_json) =
            load_json_or_quarantine::<Sample>(&json_path).unwrap();
        assert_eq!(missing_json, Sample::default());
        assert!(quarantine_json.is_none());

        let sample = Sample {
            name: "main".into(),
            count: 7,
        };
        save_yaml(&yaml_path, &sample).unwrap();
        save_json(&json_path, &sample).unwrap();
        assert!(std::fs::read_to_string(&yaml_path)
            .unwrap()
            .contains("name: main"));
        assert!(std::fs::read_to_string(&json_path)
            .unwrap()
            .contains("\"count\": 7"));

        let (loaded_yaml, quarantine) = load_yaml_or_quarantine::<Sample>(&yaml_path).unwrap();
        assert_eq!(loaded_yaml, sample);
        assert!(quarantine.is_none());
        let (loaded_json, quarantine) = load_json_or_quarantine::<Sample>(&json_path).unwrap();
        assert_eq!(loaded_json, sample);
        assert!(quarantine.is_none());
        cleanup(&dir);
    }

    #[test]
    fn corrupt_yaml_is_quarantined() {
        let dir = temp_dir("corrupt-yaml");
        let path = dir.join("settings.yaml");
        std::fs::write(&path, "name: [unterminated\n").unwrap();

        let (value, quarantine) = load_yaml_or_quarantine::<Sample>(&path).unwrap();
        assert_eq!(value, Sample::default());
        let quarantine = quarantine.expect("corrupt file should be quarantined");
        assert!(!path.exists());
        assert!(quarantine.exists());
        let name = quarantine
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(name.starts_with("settings.yaml.corrupt-"));
        assert_eq!(quarantine.parent(), Some(dir.as_path()));

        // Structurally valid YAML with an unknown field is also quarantined.
        let unknown_path = dir.join("unknown.yaml");
        std::fs::write(&unknown_path, "mystery: 1\n").unwrap();
        let (value, quarantine) = load_yaml_or_quarantine::<Sample>(&unknown_path).unwrap();
        assert_eq!(value, Sample::default());
        assert!(quarantine.is_some());
        assert!(!unknown_path.exists());
        cleanup(&dir);
    }

    #[test]
    fn corrupt_json_is_quarantined() {
        let dir = temp_dir("corrupt-json");
        let path = dir.join("state.json");
        std::fs::write(&path, "{ \"name\": ").unwrap();

        let (value, quarantine) = load_json_or_quarantine::<Sample>(&path).unwrap();
        assert_eq!(value, Sample::default());
        let quarantine = quarantine.expect("corrupt JSON should be quarantined");
        assert!(!path.exists());
        assert!(quarantine.exists());
        let name = quarantine
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(name.starts_with("state.json.corrupt-"));
        cleanup(&dir);
    }

    #[test]
    fn file_store_bundles_load_save_and_delete() {
        let dir = temp_dir("filestore");
        let yaml_path = dir.join("store.yaml");
        let json_path = dir.join("store.json");

        let mut yaml_store = FileStore::<Sample>::load_or_quarantine(&yaml_path).unwrap();
        assert_eq!(yaml_store.value, Sample::default());
        assert!(yaml_store.quarantined.is_none());
        yaml_store.value = Sample {
            name: "preset".into(),
            count: 3,
        };
        yaml_store.save().unwrap();
        assert!(yaml_path.exists());
        let reloaded = FileStore::<Sample>::load_or_quarantine(&yaml_path).unwrap();
        assert_eq!(reloaded.value, yaml_store.value);
        let mut reloaded = reloaded;
        assert!(reloaded.delete().unwrap());
        assert!(!yaml_path.exists());
        assert_eq!(reloaded.value, Sample::default());
        assert!(!reloaded.delete().unwrap());

        let json_store = FileStore::<Sample>::with_value(&json_path, yaml_store.value.clone());
        json_store.save_json().unwrap();
        let loaded = FileStore::<Sample>::load_json_or_quarantine(&json_path).unwrap();
        assert_eq!(loaded.value.count, 3);

        std::fs::write(&json_path, "not json").unwrap();
        let corrupt = FileStore::<Sample>::load_json_or_quarantine(&json_path).unwrap();
        assert_eq!(corrupt.value, Sample::default());
        assert!(corrupt.quarantined_path().is_some());
        cleanup(&dir);
    }
}
