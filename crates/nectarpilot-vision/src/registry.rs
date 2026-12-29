//! Model registry, permissive-license gate, path-traversal protection and
//! SHA-256 integrity verification.
//!
//! NectarPilot only loads open, permissively licensed model artifacts stored as
//! plain `.onnx` or `.safetensors` files. Pickled Python objects (`.pkl`),
//! PyTorch checkpoints (`.pt`/`.pth`), opaque `.bin` blobs and every model with
//! a non-permissive or unknown license are rejected before any file is read.

use crate::error::VisionError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Permissive SPDX identifiers accepted by the license gate.
pub const ALLOWED_SPDX_LICENSES: &[&str] = &[
    "MIT",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "CC0-1.0",
    "CC-BY-4.0",
    "Unlicense",
    "ISC",
];

/// File extensions accepted for model weights. Everything else (notably
/// `.pkl`, `.pt`, `.pth`, `.bin`) is rejected as unsafe or opaque.
pub const ALLOWED_MODEL_EXTENSIONS: &[&str] = &["onnx", "safetensors"];

/// Explicitly blocked extensions, reported with a dedicated message.
pub const BLOCKED_MODEL_EXTENSIONS: &[&str] =
    &["pkl", "pickle", "pt", "pth", "bin", "joblib", "ckpt"];

/// Semantic category of a model artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    TokenDetector,
    SprinklerHeatmap,
    BloomHeatmap,
    LootDetector,
    ViciousCenterNet,
    TileClassifier,
    OcrRecognizer,
    FieldBuffDetector,
}

impl ModelKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TokenDetector => "token_detector",
            Self::SprinklerHeatmap => "sprinkler_heatmap",
            Self::BloomHeatmap => "bloom_heatmap",
            Self::LootDetector => "loot_detector",
            Self::ViciousCenterNet => "vicious_centernet",
            Self::TileClassifier => "tile_classifier",
            Self::OcrRecognizer => "ocr_recognizer",
            Self::FieldBuffDetector => "field_buff_detector",
        }
    }
}

impl std::fmt::Display for ModelKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One model entry in `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    pub kind: ModelKind,
    /// Relative path inside the model directory (e.g. `token_detection.onnx`).
    pub file: String,
    /// Lowercase hex SHA-256 of the model file.
    pub sha256: String,
    pub size_bytes: u64,
    /// SPDX identifier; must be on [`ALLOWED_SPDX_LICENSES`].
    pub license: String,
    /// Recomputed during registry validation; manifests cannot self-assert it.
    #[serde(default)]
    pub spdx_allowed: bool,
    pub input_width: u32,
    pub input_height: u32,
    #[serde(default)]
    pub class_ids: Vec<String>,
    /// Relative path to the human-readable model card.
    pub model_card_path: String,
}

/// Manifest file format (`models/manifest.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelManifest {
    #[serde(default = "default_manifest_version")]
    pub version: u32,
    pub models: Vec<ModelEntry>,
}

fn default_manifest_version() -> u32 {
    1
}

/// Whether `license` is an exact member of the permissive SPDX allowlist.
pub fn is_license_allowed(license: &str) -> bool {
    ALLOWED_SPDX_LICENSES.contains(&license.trim())
}

/// Reject non-permissive, copyleft or unknown licenses.
pub fn validate_license(license: &str) -> Result<(), VisionError> {
    if is_license_allowed(license) {
        Ok(())
    } else {
        Err(VisionError::DisallowedLicense(license.trim().to_owned()))
    }
}

/// Reject `.pkl`/`.pt`/`.pth`/`.bin` and any extension outside the allowlist.
pub fn validate_model_extension(path: &Path) -> Result<(), VisionError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some(ext) if ALLOWED_MODEL_EXTENSIONS.contains(&ext) => Ok(()),
        Some(ext) if BLOCKED_MODEL_EXTENSIONS.contains(&ext) => {
            Err(VisionError::UnsafeModelFormat(format!(
                "'.{ext}' files are not allowed; only .onnx and .safetensors are accepted ({})",
                path.display()
            )))
        }
        Some(ext) => Err(VisionError::UnsafeModelFormat(format!(
            "unsupported model extension '.{ext}'; only .onnx and .safetensors are accepted ({})",
            path.display()
        ))),
        None => Err(VisionError::UnsafeModelFormat(format!(
            "model file has no extension; only .onnx and .safetensors are accepted ({})",
            path.display()
        ))),
    }
}

fn validate_relative_path(raw: &str, what: &str) -> Result<PathBuf, VisionError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(VisionError::PathTraversal(format!("{what} path is empty")));
    }
    if trimmed.contains('\0') {
        return Err(VisionError::PathTraversal(format!(
            "{what} path contains a NUL byte"
        )));
    }
    // Treat both '/' and '\' as separators so cross-platform manifests cannot
    // smuggle traversal segments through either separator.
    let unified = trimmed.replace('\\', "/");
    if unified.starts_with('/') {
        return Err(VisionError::PathTraversal(format!(
            "{what} path must be relative, got '{raw}'"
        )));
    }
    if unified.contains(':') {
        return Err(VisionError::PathTraversal(format!(
            "{what} path must not contain a drive letter or stream separator: '{raw}'"
        )));
    }
    let mut out = PathBuf::new();
    for segment in unified.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(VisionError::PathTraversal(format!(
                "{what} path contains parent traversal: '{raw}'"
            )));
        }
        out.push(segment);
    }
    if out.as_os_str().is_empty() {
        return Err(VisionError::PathTraversal(format!(
            "{what} path resolves to nothing: '{raw}'"
        )));
    }
    Ok(out)
}

/// Resolve a manifest-relative path inside `base_dir`, rejecting absolute
/// paths, drive prefixes, `..` traversal, and (when the target exists) symlink
/// escapes outside the canonical base directory.
pub fn safe_resolve_model_path(base_dir: &Path, relative: &str) -> Result<PathBuf, VisionError> {
    let rel = validate_relative_path(relative, "model")?;
    let canonical_base = std::fs::canonicalize(base_dir).map_err(|err| {
        VisionError::Io(format!(
            "cannot canonicalize model directory '{}': {err}",
            base_dir.display()
        ))
    })?;
    let candidate = canonical_base.join(&rel);
    if candidate.exists() {
        let canonical_target = std::fs::canonicalize(&candidate).map_err(|err| {
            VisionError::Io(format!(
                "cannot canonicalize model path '{}': {err}",
                candidate.display()
            ))
        })?;
        if !canonical_target.starts_with(&canonical_base) {
            return Err(VisionError::PathTraversal(format!(
                "model path '{relative}' escapes '{}'",
                base_dir.display()
            )));
        }
        Ok(canonical_target)
    } else {
        // Still verify no existing ancestor is a symlink pointing outside.
        let mut ancestor = candidate.parent();
        while let Some(dir) = ancestor {
            if dir.exists() {
                let canonical_dir = std::fs::canonicalize(dir).map_err(|err| {
                    VisionError::Io(format!("cannot canonicalize '{}': {err}", dir.display()))
                })?;
                if !canonical_dir.starts_with(&canonical_base) {
                    return Err(VisionError::PathTraversal(format!(
                        "model path '{relative}' escapes '{}'",
                        base_dir.display()
                    )));
                }
                break;
            }
            ancestor = dir.parent();
        }
        Ok(candidate)
    }
}

fn is_valid_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Validate one manifest entry, returning the normalized (lowercase) hash.
/// `spdx_allowed` is recomputed from `license` and never trusted from JSON.
fn validate_model_entry(entry: &ModelEntry) -> Result<(), VisionError> {
    if entry.id.trim().is_empty()
        || !entry
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err(VisionError::InvalidManifest(format!(
            "invalid model id '{}': use ASCII letters, digits, '_', '-' or '.'",
            entry.id
        )));
    }
    validate_license(&entry.license)?;
    let rel = validate_relative_path(&entry.file, "model file")?;
    validate_model_extension(&rel)?;
    if !is_valid_sha256_hex(entry.sha256.trim()) {
        return Err(VisionError::InvalidManifest(format!(
            "model '{}' has an invalid sha256 (expected 64 hex characters)",
            entry.id
        )));
    }
    if entry.size_bytes == 0 {
        return Err(VisionError::InvalidManifest(format!(
            "model '{}' has size_bytes = 0",
            entry.id
        )));
    }
    if entry.input_width == 0 || entry.input_height == 0 {
        return Err(VisionError::InvalidManifest(format!(
            "model '{}' has zero input dimensions",
            entry.id
        )));
    }
    if entry.class_ids.iter().any(|id| id.trim().is_empty()) {
        return Err(VisionError::InvalidManifest(format!(
            "model '{}' contains an empty class id",
            entry.id
        )));
    }
    validate_relative_path(&entry.model_card_path, "model card")?;
    Ok(())
}

/// Compute a file's SHA-256 hex digest and byte length, optionally comparing
/// against an expected digest and size.
pub fn verify_model_file(
    path: &Path,
    expected_sha256: &str,
    expected_size: Option<u64>,
) -> Result<String, VisionError> {
    let expected = expected_sha256.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&expected) {
        return Err(VisionError::InvalidManifest(format!(
            "invalid expected sha256 '{expected_sha256}' (expected 64 hex characters)"
        )));
    }
    let mut file = File::open(path).map_err(|err| {
        VisionError::Io(format!(
            "cannot open model file '{}': {err}",
            path.display()
        ))
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        hasher.update(&buf[..read]);
    }
    if let Some(expected_size) = expected_size {
        if total != expected_size {
            return Err(VisionError::InvalidManifest(format!(
                "model '{}' size mismatch: expected {expected_size} bytes, actual {total} bytes",
                path.display()
            )));
        }
    }
    let actual = hex::encode(hasher.finalize());
    if actual != expected {
        return Err(VisionError::HashMismatch { expected, actual });
    }
    Ok(actual)
}

/// Validated in-memory view of a model directory and its manifest.
#[derive(Debug, Clone)]
pub struct ModelRegistry {
    base_dir: PathBuf,
    manifest: ModelManifest,
    index: HashMap<String, usize>,
}

impl ModelRegistry {
    /// Build a registry from an already-parsed manifest, validating every
    /// entry (license, extension, paths, hash format, dimensions).
    pub fn from_manifest(
        base_dir: impl Into<PathBuf>,
        manifest: ModelManifest,
    ) -> Result<Self, VisionError> {
        let mut entries = Vec::with_capacity(manifest.models.len());
        let mut index = HashMap::new();
        for mut entry in manifest.models {
            validate_model_entry(&entry)?;
            // Never trust a manifest-provided boolean: recompute from license.
            entry.spdx_allowed = is_license_allowed(&entry.license);
            entry.sha256 = entry.sha256.trim().to_ascii_lowercase();
            if index.insert(entry.id.clone(), entries.len()).is_some() {
                return Err(VisionError::InvalidManifest(format!(
                    "duplicate model id '{}'",
                    entry.id
                )));
            }
            entries.push(entry);
        }
        Ok(Self {
            base_dir: base_dir.into(),
            manifest: ModelManifest {
                version: manifest.version,
                models: entries,
            },
            index,
        })
    }

    /// Load `manifest.json` (falling back to `models.json`) from `dir` and
    /// validate every entry.
    pub fn load_manifest(dir: &Path) -> Result<Self, VisionError> {
        let mut last_error: Option<VisionError> = None;
        let mut found: Option<(PathBuf, String)> = None;
        for name in ["manifest.json", "models.json"] {
            let path = dir.join(name);
            if path.is_file() {
                match std::fs::read_to_string(&path) {
                    Ok(text) => {
                        found = Some((path, text));
                        break;
                    }
                    Err(err) => {
                        last_error = Some(VisionError::Io(format!(
                            "cannot read manifest '{}': {err}",
                            path.display()
                        )));
                    }
                }
            }
        }
        let (path, text) = match found {
            Some(found) => found,
            None => {
                return Err(last_error.unwrap_or_else(|| {
                    VisionError::InvalidManifest(format!(
                        "no manifest.json found in '{}'",
                        dir.display()
                    ))
                }))
            }
        };
        let manifest: ModelManifest = serde_json::from_str(&text).map_err(|err| {
            VisionError::InvalidManifest(format!("failed to parse '{}': {err}", path.display()))
        })?;
        Self::from_manifest(dir, manifest)
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn manifest(&self) -> &ModelManifest {
        &self.manifest
    }

    pub fn entries(&self) -> &[ModelEntry] {
        &self.manifest.models
    }

    pub fn len(&self) -> usize {
        self.manifest.models.len()
    }

    pub fn is_empty(&self) -> bool {
        self.manifest.models.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&ModelEntry> {
        self.index.get(id).map(|&idx| &self.manifest.models[idx])
    }

    /// All entries of a given kind in manifest order.
    pub fn by_kind(&self, kind: ModelKind) -> impl Iterator<Item = &ModelEntry> {
        self.manifest.models.iter().filter(move |e| e.kind == kind)
    }

    /// Resolve an entry's relative model path safely (rejecting traversal,
    /// symlink escapes and unsafe extensions).
    pub fn resolve_path(&self, id: &str) -> Result<PathBuf, VisionError> {
        let entry = self
            .get(id)
            .ok_or_else(|| VisionError::ModelNotFound(id.to_owned()))?;
        let path = safe_resolve_model_path(&self.base_dir, &entry.file)?;
        validate_model_extension(&path)?;
        Ok(path)
    }

    /// Resolve, then verify size and SHA-256 of the model artifact.
    pub fn verify_entry(&self, id: &str) -> Result<PathBuf, VisionError> {
        let entry = self
            .get(id)
            .ok_or_else(|| VisionError::ModelNotFound(id.to_owned()))?;
        let path = self.resolve_path(id)?;
        verify_model_file(&path, &entry.sha256, Some(entry.size_bytes))?;
        Ok(path)
    }

    /// Resolve a model card path safely and verify that it exists.
    pub fn verify_model_card(&self, id: &str) -> Result<PathBuf, VisionError> {
        let entry = self
            .get(id)
            .ok_or_else(|| VisionError::ModelNotFound(id.to_owned()))?;
        let path = safe_resolve_model_path(&self.base_dir, &entry.model_card_path)?;
        if !path.is_file() {
            return Err(VisionError::ModelNotFound(format!(
                "model card for '{}' not found at '{}'",
                id,
                path.display()
            )));
        }
        Ok(path)
    }

    /// Verify every entry's model file and model card.
    pub fn verify_all(&self) -> Result<(), VisionError> {
        for entry in self.entries() {
            self.verify_entry(&entry.id)?;
            self.verify_model_card(&entry.id)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_model_dir(label: &str) -> PathBuf {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "nectarpilot-vision-registry-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hex::encode(hasher.finalize())
    }

    fn entry_for(id: &str, file: &str, bytes: &[u8], license: &str) -> ModelEntry {
        ModelEntry {
            id: id.to_owned(),
            kind: ModelKind::TokenDetector,
            file: file.to_owned(),
            sha256: sha256_hex(bytes),
            size_bytes: bytes.len() as u64,
            license: license.to_owned(),
            spdx_allowed: false,
            input_width: 640,
            input_height: 640,
            class_ids: vec!["honey".to_owned(), "pollen".to_owned()],
            model_card_path: format!("{id}.md"),
        }
    }

    fn write_manifest(dir: &Path, entries: Vec<ModelEntry>) {
        let manifest = ModelManifest {
            version: 1,
            models: entries,
        };
        std::fs::write(
            dir.join("manifest.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn accepts_valid_manifest_and_verifies_hash() {
        let dir = temp_model_dir("valid");
        let bytes = b"clean-room synthetic onnx bytes";
        std::fs::write(dir.join("token_detection.onnx"), bytes).unwrap();
        std::fs::write(dir.join("token.md"), "# Model card").unwrap();
        write_manifest(
            &dir,
            vec![entry_for("token", "token_detection.onnx", bytes, "MIT")],
        );

        let registry = ModelRegistry::load_manifest(&dir).unwrap();
        assert_eq!(registry.len(), 1);
        let entry = registry.get("token").unwrap();
        assert!(entry.spdx_allowed);
        assert!(is_license_allowed(&entry.license));
        assert_eq!(registry.by_kind(ModelKind::TokenDetector).count(), 1);
        let path = registry.verify_entry("token").unwrap();
        assert_eq!(
            path,
            std::fs::canonicalize(dir.join("token_detection.onnx")).unwrap()
        );
        registry.verify_model_card("token").unwrap();
        registry.verify_all().unwrap();
        assert!(matches!(
            registry.verify_entry("missing"),
            Err(VisionError::ModelNotFound(_))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_sha256_and_size_mismatch() {
        let dir = temp_model_dir("hash");
        let bytes = b"original bytes";
        std::fs::write(dir.join("model.onnx"), bytes).unwrap();
        std::fs::write(dir.join("m.md"), "# card").unwrap();
        let mut entry = entry_for("m", "model.onnx", bytes, "Apache-2.0");
        entry.model_card_path = "m.md".to_owned();
        let mut tampered = entry.clone();
        tampered.sha256 = "0".repeat(64);
        let registry = ModelRegistry::from_manifest(
            &dir,
            ModelManifest {
                version: 1,
                models: vec![tampered],
            },
        )
        .unwrap();
        assert!(matches!(
            registry.verify_entry("m"),
            Err(VisionError::HashMismatch { .. })
        ));

        // Wrong size fails before/after hashing.
        let mut wrong_size = entry.clone();
        wrong_size.size_bytes += 1;
        let registry = ModelRegistry::from_manifest(
            &dir,
            ModelManifest {
                version: 1,
                models: vec![wrong_size],
            },
        )
        .unwrap();
        assert!(matches!(
            registry.verify_entry("m"),
            Err(VisionError::InvalidManifest(_))
        ));

        // Standalone helper computes matching digest.
        let actual = verify_model_file(
            &dir.join("model.onnx"),
            &entry.sha256,
            Some(bytes.len() as u64),
        )
        .unwrap();
        assert_eq!(actual, entry.sha256);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_copyleft_and_unknown_licenses() {
        let dir = temp_model_dir("license");
        let bytes = b"weights";
        std::fs::write(dir.join("m.onnx"), bytes).unwrap();
        for bad in [
            "AGPL-3.0",
            "AGPL-3.0-only",
            "GPL-3.0",
            "Proprietary",
            "unknown",
            "",
        ] {
            let entry = entry_for("m", "m.onnx", bytes, bad);
            let err = ModelRegistry::from_manifest(
                &dir,
                ModelManifest {
                    version: 1,
                    models: vec![entry],
                },
            )
            .unwrap_err();
            assert!(
                matches!(err, VisionError::DisallowedLicense(_)),
                "{bad}: {err:?}"
            );
        }
        // A manifest cannot self-assert spdx_allowed for a bad license.
        let mut forged = entry_for("m", "m.onnx", bytes, "AGPL-3.0");
        forged.spdx_allowed = true;
        assert!(ModelRegistry::from_manifest(
            &dir,
            ModelManifest {
                version: 1,
                models: vec![forged]
            }
        )
        .is_err());

        for good in ALLOWED_SPDX_LICENSES {
            let entry = entry_for("m", "m.onnx", bytes, good);
            let registry = ModelRegistry::from_manifest(
                &dir,
                ModelManifest {
                    version: 1,
                    models: vec![entry],
                },
            )
            .unwrap();
            assert!(registry.get("m").unwrap().spdx_allowed, "{good}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_unsafe_and_opaque_extensions() {
        let dir = temp_model_dir("ext");
        let bytes = b"weights";
        for file in [
            "model.pkl",
            "model.PT",
            "model.pth",
            "model.bin",
            "model.pickle",
        ] {
            let entry = entry_for("m", file, bytes, "MIT");
            let err = ModelRegistry::from_manifest(
                &dir,
                ModelManifest {
                    version: 1,
                    models: vec![entry],
                },
            )
            .unwrap_err();
            assert!(
                matches!(err, VisionError::UnsafeModelFormat(_)),
                "{file}: {err:?}"
            );
            assert!(matches!(
                validate_model_extension(Path::new(file)),
                Err(VisionError::UnsafeModelFormat(_))
            ));
        }
        // Both allowed extensions pass.
        for file in ["model.onnx", "nested/model.SAFETENSORS"] {
            validate_model_extension(Path::new(file)).unwrap();
            let entry = entry_for("m", file, bytes, "MIT");
            let registry = ModelRegistry::from_manifest(
                &dir,
                ModelManifest {
                    version: 1,
                    models: vec![entry],
                },
            )
            .unwrap();
            assert_eq!(registry.get("m").unwrap().file, file);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_path_traversal_and_absolute_paths() {
        let dir = temp_model_dir("traversal");
        let bytes = b"weights";
        for bad in [
            "../evil.onnx",
            "sub/../../evil.onnx",
            "..\\evil.onnx",
            "/etc/passwd.onnx",
            "C:\\evil.onnx",
            "C:/evil.onnx",
            "\\\\server\\share\\evil.onnx",
            "",
        ] {
            let err = safe_resolve_model_path(&dir, bad).unwrap_err();
            assert!(
                matches!(err, VisionError::PathTraversal(_)),
                "{bad}: {err:?}"
            );

            let mut entry = entry_for("m", "ok.onnx", bytes, "MIT");
            entry.file = bad.to_owned();
            let err = ModelRegistry::from_manifest(
                &dir,
                ModelManifest {
                    version: 1,
                    models: vec![entry],
                },
            )
            .unwrap_err();
            assert!(
                matches!(
                    err,
                    VisionError::PathTraversal(_) | VisionError::UnsafeModelFormat(_)
                ),
                "{bad}: {err:?}"
            );
        }
        // Valid nested relative path is accepted.
        let resolved = safe_resolve_model_path(&dir, "nested/model.onnx").unwrap();
        assert!(resolved.starts_with(std::fs::canonicalize(&dir).unwrap()));

        // Model card path traversal is rejected too.
        let mut card = entry_for("m", "ok.onnx", bytes, "MIT");
        card.model_card_path = "../outside.md".to_owned();
        assert!(matches!(
            ModelRegistry::from_manifest(
                &dir,
                ModelManifest {
                    version: 1,
                    models: vec![card]
                }
            ),
            Err(VisionError::PathTraversal(_))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn manifest_round_trip_and_validation_defaults() {
        let dir = temp_model_dir("json");
        let bytes = b"model";
        std::fs::write(dir.join("m.onnx"), bytes).unwrap();
        std::fs::write(dir.join("m.md"), "card").unwrap();
        let json = format!(
            r#"{{"models":[{{"id":"m","kind":"sprinkler_heatmap","file":"m.onnx","sha256":"{}","size_bytes":{},"license":"CC-BY-4.0","input_width":256,"input_height":256,"model_card_path":"m.md"}}]}}"#,
            sha256_hex(bytes).to_uppercase(),
            bytes.len()
        );
        std::fs::write(dir.join("manifest.json"), json).unwrap();
        let registry = ModelRegistry::load_manifest(&dir).unwrap();
        let entry = registry.get("m").unwrap();
        assert_eq!(entry.kind, ModelKind::SprinklerHeatmap);
        assert_eq!(entry.sha256, sha256_hex(bytes)); // normalized lowercase
        assert!(entry.spdx_allowed);
        assert!(entry.class_ids.is_empty());
        registry.verify_all().unwrap();

        // Duplicate ids rejected.
        let entry = entry_for("dup", "m.onnx", bytes, "MIT");
        assert!(matches!(
            ModelRegistry::from_manifest(
                &dir,
                ModelManifest {
                    version: 1,
                    models: vec![entry.clone(), entry]
                }
            ),
            Err(VisionError::InvalidManifest(_))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }
}
