//! Pattern library loader, lookup, and `notify`-based hot-reload watcher.
//!
//! The library knows about two pattern formats:
//! - YAML declarative plans (`.yaml` / `.yml`) validated through [`PatternPlan`].
//! - Lua 5.4 scripts (`.lua`) statically checked and compiled through
//!   [`LuaSandbox`] so their metadata is available for listing.
//!
//! Pattern ids are always validated before use. Path separators, `..`
//! traversal segments, control characters, and characters outside
//! `[A-Za-z0-9_-]` are rejected so an id can never escape a pattern directory.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};

use crate::error::ScriptError;
use crate::lua_sandbox::{LuaPatternMetadata, LuaSandbox};
use crate::plan::PatternPlan;

/// Pattern source format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternKind {
    Yaml,
    Lua,
}

/// One pattern discovered in the library or embedded as a built-in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatternEntry {
    /// Stable id derived from the file stem (`pine_tree`, `forage_loop`, ...).
    pub id: String,
    /// Human-readable display name (`SetName(...)` for Lua, `name:` for YAML).
    pub name: String,
    /// Source format of this pattern.
    pub kind: PatternKind,
    /// Location on disk (or the bundled path for embedded built-ins).
    pub path: PathBuf,
    /// Lua metadata, when the pattern is a Lua pattern that compiled cleanly.
    #[serde(default)]
    pub metadata: Option<LuaPatternMetadata>,
    /// Raw pattern source text.
    pub source: String,
}

/// Validate a pattern id.
///
/// Rejects empty ids, path separators (`/`, `\`), any `..` traversal, control
/// characters, and anything outside `[A-Za-z0-9_-]`.
pub fn validate_pattern_id(id: &str) -> Result<(), ScriptError> {
    if id.is_empty() {
        return Err(ScriptError::Invalid(
            "pattern id must not be empty".to_owned(),
        ));
    }
    if id.contains('/') || id.contains('\\') {
        return Err(ScriptError::Invalid(format!(
            "pattern id `{id}` must not contain path separators"
        )));
    }
    if id == "." || id == ".." || id.contains("..") {
        return Err(ScriptError::Invalid(format!(
            "pattern id `{id}` must not contain directory traversal"
        )));
    }
    if id.len() > 64 {
        return Err(ScriptError::Invalid(format!(
            "pattern id `{id}` must be at most 64 characters"
        )));
    }
    if id.chars().any(|c| c == '\0' || c.is_control()) {
        return Err(ScriptError::Invalid(format!(
            "pattern id `{id}` must not contain control characters"
        )));
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(ScriptError::Invalid(format!(
            "pattern id `{id}` may only contain ASCII letters, digits, '_' or '-'"
        )));
    }
    Ok(())
}

fn pattern_id_from_path(path: &Path) -> Result<String, ScriptError> {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| {
            ScriptError::Invalid(format!(
                "pattern file `{}` has no valid file stem",
                path.display()
            ))
        })?;
    validate_pattern_id(stem)?;
    Ok(stem.to_owned())
}

fn kind_from_extension(path: &Path) -> Option<PatternKind> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "yaml" | "yml" => Some(PatternKind::Yaml),
        "lua" => Some(PatternKind::Lua),
        _ => None,
    }
}

fn parse_pattern_source(
    id: &str,
    kind: PatternKind,
    path: &Path,
    source: String,
) -> Result<PatternEntry, ScriptError> {
    match kind {
        PatternKind::Lua => {
            let mut metadata = LuaSandbox::check_pattern(&source)?;
            metadata.source_path = Some(path.to_path_buf());
            let name = metadata.name.clone();
            Ok(PatternEntry {
                id: id.to_owned(),
                name,
                kind,
                path: path.to_path_buf(),
                metadata: Some(metadata),
                source,
            })
        }
        PatternKind::Yaml => {
            let plan = PatternPlan::from_yaml_str(&source)?;
            let name = plan.name.clone();
            Ok(PatternEntry {
                id: id.to_owned(),
                name,
                kind,
                path: path.to_path_buf(),
                metadata: None,
                source,
            })
        }
    }
}

fn same_file_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(canonical_a), Ok(canonical_b)) = (a.canonicalize(), b.canonicalize()) {
        return canonical_a == canonical_b;
    }
    a.file_name() == b.file_name()
        && match (a.parent(), b.parent()) {
            (Some(parent_a), Some(parent_b)) => {
                match (parent_a.canonicalize(), parent_b.canonicalize()) {
                    (Ok(canonical_a), Ok(canonical_b)) => canonical_a == canonical_b,
                    _ => parent_a == parent_b,
                }
            }
            _ => false,
        }
}

/// In-memory index of patterns loaded from one or more directories.
#[derive(Debug, Clone, Default)]
pub struct PatternLibrary {
    patterns: BTreeMap<String, PatternEntry>,
    dirs: Vec<PathBuf>,
}

impl PatternLibrary {
    /// Create an empty library with no watched directories.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a library pre-populated with the embedded clean-room Lua patterns.
    pub fn with_builtins() -> Self {
        let mut library = Self::new();
        for entry in builtin_lua_patterns() {
            let _ = library.upsert_entry(entry);
        }
        library
    }

    /// Load every supported pattern file from each existing directory.
    ///
    /// Missing directories are ignored so optional user config directories do
    /// not break startup. Individual malformed pattern files are skipped.
    pub fn load_dirs(dirs: &[PathBuf]) -> Result<Self, ScriptError> {
        let mut library = Self::new();
        for dir in dirs {
            if dir.exists() {
                library.load_dir(dir)?;
            }
        }
        Ok(library)
    }

    /// Load every supported pattern file in `dir`, returning the ids of the
    /// patterns that were successfully loaded (sorted for determinism).
    ///
    /// Individual invalid pattern files are skipped; call [`Self::load_file`]
    /// directly when you need the parse error.
    pub fn load_dir(&mut self, dir: &Path) -> Result<Vec<String>, ScriptError> {
        let mut files: Vec<PathBuf> = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file() && kind_from_extension(&path).is_some() {
                files.push(path);
            }
        }
        files.sort();

        let mut loaded = Vec::new();
        for path in files {
            if let Ok(id) = self.load_file(&path) {
                loaded.push(id);
            }
        }
        if !self.dirs.iter().any(|existing| existing == dir) {
            self.dirs.push(dir.to_path_buf());
        }
        Ok(loaded)
    }

    /// Parse and load (or replace) a single pattern file, returning its id.
    pub fn load_file(&mut self, path: &Path) -> Result<String, ScriptError> {
        let kind = kind_from_extension(path).ok_or_else(|| {
            ScriptError::Invalid(format!(
                "unsupported pattern file extension: {}",
                path.display()
            ))
        })?;
        let id = pattern_id_from_path(path)?;
        let source = std::fs::read_to_string(path)?;
        let entry = parse_pattern_source(&id, kind, path, source)?;
        self.patterns.insert(id.clone(), entry);
        Ok(id)
    }

    /// Insert a pre-built entry after validating its id.
    pub fn upsert_entry(&mut self, entry: PatternEntry) -> Result<(), ScriptError> {
        validate_pattern_id(&entry.id)?;
        self.patterns.insert(entry.id.clone(), entry);
        Ok(())
    }

    /// Remove a pattern by id, returning the removed entry.
    pub fn remove(&mut self, id: &str) -> Option<PatternEntry> {
        validate_pattern_id(id).ok()?;
        self.patterns.remove(id)
    }

    /// Direct id lookup. Invalid/traversal ids never match.
    pub fn get(&self, id: &str) -> Option<&PatternEntry> {
        validate_pattern_id(id).ok()?;
        self.patterns.get(id)
    }

    /// Lookup by display name (exact first, then ASCII case-insensitive).
    pub fn lookup_by_name(&self, name: &str) -> Option<&PatternEntry> {
        self.patterns
            .values()
            .find(|entry| entry.name == name)
            .or_else(|| {
                self.patterns
                    .values()
                    .find(|entry| entry.name.eq_ignore_ascii_case(name))
            })
    }

    /// Lookup by id first, then by display name.
    pub fn find(&self, id_or_name: &str) -> Option<&PatternEntry> {
        self.get(id_or_name)
            .or_else(|| self.lookup_by_name(id_or_name))
    }

    /// Number of loaded patterns.
    pub fn len(&self) -> usize {
        self.patterns.len()
    }

    /// True when no patterns are loaded.
    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    /// All pattern ids in sorted order.
    pub fn ids(&self) -> Vec<String> {
        self.patterns.keys().cloned().collect()
    }

    /// All entries in id order.
    pub fn list(&self) -> Vec<&PatternEntry> {
        self.patterns.values().collect()
    }

    /// Directories registered with this library.
    pub fn dirs(&self) -> &[PathBuf] {
        &self.dirs
    }

    /// Reload one file from disk (create, modify, or delete).
    ///
    /// Returns `Ok(Some(id))` when the change altered the library and
    /// `Ok(None)` when the file is unchanged or not a supported pattern path.
    /// Deletions remove the matching entry and report its id.
    pub fn reload_file(&mut self, path: &Path) -> Result<Option<String>, ScriptError> {
        let existing_id = self
            .patterns
            .iter()
            .find(|(_, entry)| same_file_path(&entry.path, path))
            .map(|(id, _)| id.clone());

        if !path.exists() {
            let Some(id) = existing_id else {
                return Ok(None);
            };
            self.patterns.remove(&id);
            return Ok(Some(id));
        }

        let Some(kind) = kind_from_extension(path) else {
            return Ok(None);
        };
        let id = pattern_id_from_path(path)?;
        let source = std::fs::read_to_string(path)?;
        let new_entry = parse_pattern_source(&id, kind, path, source)?;

        if let Some(old_entry) = self.patterns.get(&id) {
            if old_entry == &new_entry {
                return Ok(None);
            }
        }
        self.patterns.insert(id.clone(), new_entry);
        Ok(Some(id))
    }

    /// Reload a batch of changed paths, returning deduplicated changed ids.
    pub fn reload_paths(&mut self, paths: &[PathBuf]) -> Vec<String> {
        let mut changed = Vec::new();
        for path in paths {
            if let Ok(Some(id)) = self.reload_file(path) {
                if !changed.contains(&id) {
                    changed.push(id);
                }
            }
        }
        changed
    }

    /// Start a `notify` watcher on the library's registered directories plus
    /// any extra directories.
    ///
    /// Call [`Self::poll_watcher`] periodically to drain events, reload the
    /// affected files, and receive the ids of patterns whose content changed.
    pub fn watch(&self, extra_dirs: &[PathBuf]) -> Result<PatternWatcher, ScriptError> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |event| {
            let _ = sender.send(event);
        })
        .map_err(|error| {
            ScriptError::Invalid(format!("pattern file watcher unavailable: {error}"))
        })?;

        let mut watched_dirs = Vec::new();
        for dir in self.dirs.iter().chain(extra_dirs.iter()) {
            if watched_dirs.contains(dir) || !dir.exists() {
                continue;
            }
            watcher
                .watch(dir, RecursiveMode::NonRecursive)
                .map_err(|error| {
                    ScriptError::Invalid(format!(
                        "pattern file watcher cannot watch {}: {error}",
                        dir.display()
                    ))
                })?;
            watched_dirs.push(dir.clone());
        }

        Ok(PatternWatcher {
            _watcher: watcher,
            receiver,
            watched_dirs,
        })
    }

    /// Drain pending filesystem events and reload affected pattern files.
    ///
    /// Returns the ids of patterns whose content changed since the last poll.
    /// Pure `Access` events are ignored so our own reads do not cause churn.
    pub fn poll_watcher(&mut self, watcher: &PatternWatcher) -> Vec<String> {
        let mut changed = Vec::new();
        while let Ok(event) = watcher.receiver.try_recv() {
            let Ok(event) = event else {
                continue;
            };
            if matches!(event.kind, notify::EventKind::Access(_)) {
                continue;
            }
            for path in event.paths {
                let outcome = self.reload_file(&path);
                if let Ok(Some(id)) = outcome {
                    if !changed.contains(&id) {
                        changed.push(id);
                    }
                }
            }
        }
        changed
    }
}

/// Handle to an active `notify` watcher created by [`PatternLibrary::watch`].
///
/// Dropping this handle stops filesystem notifications.
pub struct PatternWatcher {
    _watcher: RecommendedWatcher,
    receiver: std::sync::mpsc::Receiver<notify::Result<notify::Event>>,
    watched_dirs: Vec<PathBuf>,
}

impl PatternWatcher {
    /// Directories currently under observation.
    pub fn watched_dirs(&self) -> &[PathBuf] {
        &self.watched_dirs
    }
}

const BUILTIN_LUA_PATTERNS: &[(&str, &str)] = &[
    (
        "pine_tree",
        include_str!("../../../config/patterns/lua/pine_tree.lua"),
    ),
    (
        "blue_flower",
        include_str!("../../../config/patterns/lua/blue_flower.lua"),
    ),
    (
        "bamboo",
        include_str!("../../../config/patterns/lua/bamboo.lua"),
    ),
    (
        "pepper",
        include_str!("../../../config/patterns/lua/pepper.lua"),
    ),
    (
        "rose",
        include_str!("../../../config/patterns/lua/rose.lua"),
    ),
    (
        "cactus",
        include_str!("../../../config/patterns/lua/cactus.lua"),
    ),
    (
        "clover",
        include_str!("../../../config/patterns/lua/clover.lua"),
    ),
    (
        "spider",
        include_str!("../../../config/patterns/lua/spider.lua"),
    ),
    (
        "pumpkin",
        include_str!("../../../config/patterns/lua/pumpkin.lua"),
    ),
    (
        "sunflower",
        include_str!("../../../config/patterns/lua/sunflower.lua"),
    ),
    (
        "coconut",
        include_str!("../../../config/patterns/lua/coconut.lua"),
    ),
    (
        "mountain",
        include_str!("../../../config/patterns/lua/mountain.lua"),
    ),
    (
        "squares_drift",
        include_str!("../../../config/patterns/lua/squares_drift.lua"),
    ),
];

/// Raw `(id, source)` pairs for the embedded clean-room Lua gather patterns.
pub fn builtin_lua_sources() -> &'static [(&'static str, &'static str)] {
    BUILTIN_LUA_PATTERNS
}

/// Build [`PatternEntry`] values for every embedded clean-room Lua pattern.
///
/// Metadata is compiled through the sandbox. All bundled patterns are unit
/// tested to compile; if one ever regresses, its `metadata` is `None` rather
/// than panicking the process.
pub fn builtin_lua_patterns() -> Vec<PatternEntry> {
    BUILTIN_LUA_PATTERNS
        .iter()
        .map(|(id, source)| {
            let path = PathBuf::from(format!("config/patterns/lua/{id}.lua"));
            let metadata = LuaSandbox::check_pattern(source).ok().map(|mut meta| {
                meta.source_path = Some(path.clone());
                meta
            });
            let name = metadata
                .as_ref()
                .map(|meta| meta.name.clone())
                .unwrap_or_else(|| (*id).to_owned());
            PatternEntry {
                id: (*id).to_owned(),
                name,
                kind: PatternKind::Lua,
                path,
                metadata,
                source: (*source).to_owned(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::FlatStep;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    const FORAGE_LOOP: &str = include_str!("../../../config/patterns/forage_loop.yaml");
    const SAMPLE_LUA: &str = r#"
-- @Settings {"yaw": 2, "position": "center"}
SetName("Sample Pattern")
SetLength(10)
SetWidth(5)
SetRepetitions(2)
Walk(Direction.Forward, 8)
Sleep(50)
Status("sample")
"#;

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "nectarpilot-script-{label}-{}-{unique}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn validates_pattern_ids_and_rejects_traversal() {
        for good in ["pine_tree", "forage_loop", "A-Z_09", "pattern-1"] {
            validate_pattern_id(good).unwrap_or_else(|error| panic!("{good}: {error}"));
        }
        for bad in [
            "",
            ".",
            "..",
            "../evil",
            "..\\evil",
            "dir/pattern",
            "dir\\pattern",
            "a..b",
            "bad id",
            "x.lua",
            "with\0nul",
            "with\nnewline",
        ] {
            let error = validate_pattern_id(bad).unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains("pattern id"),
                "unexpected message for {bad:?}: {message}"
            );
        }
    }

    #[test]
    fn loads_yaml_and_lua_from_directories_and_looks_up_by_id_or_name() {
        let dir = TempDir::new("load");
        std::fs::write(dir.path.join("forage_loop.yaml"), FORAGE_LOOP).unwrap();
        std::fs::write(dir.path.join("sample.lua"), SAMPLE_LUA).unwrap();
        // Unsupported extension is ignored.
        std::fs::write(dir.path.join("notes.txt"), "ignored").unwrap();
        // Malformed pattern file is skipped by directory loading.
        std::fs::write(dir.path.join("broken.lua"), "SetName('broken'").unwrap();

        let mut library = PatternLibrary::load_dirs(std::slice::from_ref(&dir.path)).unwrap();
        let mut ids = library.ids();
        ids.sort();
        assert_eq!(ids, vec!["forage_loop", "sample"]);
        assert_eq!(library.len(), 2);
        assert!(!library.is_empty());
        assert_eq!(library.dirs(), std::slice::from_ref(&dir.path));

        let yaml = library.get("forage_loop").unwrap();
        assert_eq!(yaml.kind, PatternKind::Yaml);
        assert_eq!(yaml.name, "forage_loop");
        assert!(yaml.metadata.is_none());
        assert_eq!(yaml.path, dir.path.join("forage_loop.yaml"));
        assert_eq!(yaml.source, FORAGE_LOOP);

        let lua = library.get("sample").unwrap();
        assert_eq!(lua.kind, PatternKind::Lua);
        assert_eq!(lua.name, "Sample Pattern");
        let metadata = lua.metadata.as_ref().unwrap();
        assert_eq!(metadata.name, "Sample Pattern");
        assert_eq!(metadata.length, 10.0);
        assert_eq!(metadata.width, 5.0);
        assert_eq!(metadata.repetitions, 2);
        assert_eq!(metadata.source_path, Some(dir.path.join("sample.lua")));
        assert_eq!(
            metadata.settings,
            Some(serde_json::json!({"yaw": 2, "position": "center"}))
        );

        // Lookup by id and by display name.
        assert_eq!(library.find("sample").unwrap().id, "sample");
        assert_eq!(library.find("Sample Pattern").unwrap().id, "sample");
        assert_eq!(library.find("sample pattern").unwrap().id, "sample");
        assert_eq!(library.find("forage_loop").unwrap().id, "forage_loop");
        assert!(library.find("does_not_exist").is_none());
        assert_eq!(
            library.lookup_by_name("Sample Pattern").unwrap().id,
            "sample"
        );

        // Traversal ids never resolve.
        assert!(library.get("../forage_loop").is_none());
        assert!(library.find("../sample").is_none());
        assert!(library.get("sample.lua").is_none());

        // Loading invalid file directly surfaces the error.
        let error = library.load_file(&dir.path.join("broken.lua")).unwrap_err();
        assert!(matches!(
            error,
            ScriptError::Lua(_) | ScriptError::Invalid(_)
        ));

        // Reload with no changes reports nothing; a change reports the id.
        assert_eq!(
            library.reload_file(&dir.path.join("sample.lua")).unwrap(),
            None
        );
        let updated = SAMPLE_LUA.replace("Sample Pattern", "Renamed Pattern");
        std::fs::write(dir.path.join("sample.lua"), &updated).unwrap();
        assert_eq!(
            library.reload_file(&dir.path.join("sample.lua")).unwrap(),
            Some("sample".to_owned())
        );
        assert_eq!(library.get("sample").unwrap().name, "Renamed Pattern");

        // Deletion removes the entry and reports its id.
        std::fs::remove_file(dir.path.join("sample.lua")).unwrap();
        assert_eq!(
            library.reload_file(&dir.path.join("sample.lua")).unwrap(),
            Some("sample".to_owned())
        );
        assert!(library.get("sample").is_none());
    }

    #[test]
    fn missing_directories_are_ignored_by_load_dirs() {
        let missing = std::env::temp_dir().join("nectarpilot-script-definitely-missing-dir-xyz");
        let library = PatternLibrary::load_dirs(&[missing]).unwrap();
        assert!(library.is_empty());
    }

    #[test]
    fn upsert_rejects_invalid_ids_and_remove_validates() {
        let mut library = PatternLibrary::new();
        let mut entry = builtin_lua_patterns().remove(0);
        entry.id = "../evil".to_owned();
        let error = library.upsert_entry(entry.clone()).unwrap_err();
        assert!(
            error.to_string().contains("path separators")
                || error.to_string().contains("traversal")
        );

        entry.id = "good_id".to_owned();
        library.upsert_entry(entry).unwrap();
        assert_eq!(library.len(), 1);
        assert!(library.remove("../good_id").is_none());
        assert!(library.remove("good_id").is_some());
        assert!(library.is_empty());
    }

    #[test]
    fn builtin_lua_patterns_embed_all_thirteen_and_compile() {
        let expected = [
            "pine_tree",
            "blue_flower",
            "bamboo",
            "pepper",
            "rose",
            "cactus",
            "clover",
            "spider",
            "pumpkin",
            "sunflower",
            "coconut",
            "mountain",
            "squares_drift",
        ];
        assert_eq!(builtin_lua_sources().len(), 13);
        assert_eq!(builtin_lua_patterns().len(), 13);

        let entries = builtin_lua_patterns();
        let ids: Vec<&str> = entries.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, expected);

        for entry in &entries {
            assert_eq!(entry.kind, PatternKind::Lua);
            assert!(!entry.name.is_empty(), "{} has empty name", entry.id);
            let metadata = entry
                .metadata
                .as_ref()
                .unwrap_or_else(|| panic!("{} failed metadata compile", entry.id));
            assert_eq!(metadata.name, entry.name);
            assert!(metadata.settings.is_some(), "{} lacks @Settings", entry.id);
            assert_eq!(
                metadata.source_path,
                Some(PathBuf::from(format!(
                    "config/patterns/lua/{}.lua",
                    entry.id
                )))
            );

            // Every embedded source passes static checks and expands within
            // the default budget into a non-empty step list.
            crate::lua_sandbox::static_check(&entry.source).unwrap();
            let (compiled_meta, steps) = LuaSandbox::compile_and_expand(
                &entry.source,
                &crate::lua_sandbox::LuaPatternContext::default(),
                crate::lua_sandbox::LuaBudget::default(),
            )
            .unwrap_or_else(|error| panic!("{} failed to expand: {error}", entry.id));
            assert_eq!(compiled_meta.name, metadata.name);
            assert!(!steps.is_empty(), "{} produced no steps", entry.id);
            assert!(steps.len() <= 512, "{} exceeded default budget", entry.id);
            assert!(
                steps.iter().all(
                    |step| !matches!(step, FlatStep::Status { message } if message.is_empty())
                ),
                "{} emitted an empty status",
                entry.id
            );
            // Pattern.* metadata is consistent with SetLength/SetWidth etc.
            assert!(compiled_meta.length > 0.0, "{} length unset", entry.id);
            assert!(compiled_meta.width > 0.0, "{} width unset", entry.id);
            assert!(
                compiled_meta.repetitions >= 1,
                "{} repetitions unset",
                entry.id
            );
            assert!(
                compiled_meta.alignment > 0.0,
                "{} alignment unset",
                entry.id
            );
        }

        let library = PatternLibrary::with_builtins();
        assert_eq!(library.len(), 13);
        assert!(library.get("pine_tree").is_some());
        assert!(library.find("Blue Flower").is_some());
    }

    #[test]
    fn watcher_reports_changed_pattern_ids() {
        let dir = TempDir::new("watch");
        let path = dir.path.join("watch_me.lua");
        std::fs::write(&path, SAMPLE_LUA).unwrap();

        let mut library = PatternLibrary::load_dirs(std::slice::from_ref(&dir.path)).unwrap();
        assert_eq!(library.len(), 1);
        let watcher = library.watch(&[]).unwrap();
        assert_eq!(watcher.watched_dirs(), std::slice::from_ref(&dir.path));

        // Let the OS watcher register before modifying the file.
        std::thread::sleep(Duration::from_millis(120));
        let updated = SAMPLE_LUA.replace("Sample Pattern", "Watched Pattern");
        std::fs::write(&path, &updated).unwrap();

        let mut changed = Vec::new();
        for _ in 0..120 {
            changed = library.poll_watcher(&watcher);
            if changed.iter().any(|id| id == "watch_me") {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            changed.iter().any(|id| id == "watch_me"),
            "watcher did not report watch_me change; got {changed:?}"
        );
        assert_eq!(library.get("watch_me").unwrap().name, "Watched Pattern");

        // Polling again without changes returns nothing.
        std::thread::sleep(Duration::from_millis(50));
        let again = library.poll_watcher(&watcher);
        assert!(again.is_empty(), "unexpected repeated change: {again:?}");
    }

    #[test]
    fn builtin_pattern_files_on_disk_match_embedded_sources() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/patterns/lua");
        let mut library = PatternLibrary::new();
        let loaded = library.load_dir(&dir).unwrap();
        assert_eq!(loaded.len(), 13);
        for (id, source) in builtin_lua_sources() {
            let entry = library.get(id).unwrap_or_else(|| panic!("missing {id}"));
            assert_eq!(
                &entry.source, source,
                "{id} disk source differs from embedded"
            );
        }
    }
}
