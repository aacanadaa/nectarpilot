use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

fn bin() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nectarpilot"));
    command.env_remove("NECTARPILOT_CONFIG");
    command.env_remove("NECTARPILOT_MCP");
    command
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "nectarpilot-cli-test-{tag}-{}-{unique}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

const SECRET_WEBHOOK: &str =
    "https://discord.com/api/webhooks/123456789012345678/WEBHOOK_SECRET_ABC123";
const SECRET_PRIVATE_LINK: &str =
    "https://www.roblox.com/games/1818/Bee-Swarm-Simulator?privateServerLinkCode=PRIVATE_LINK_SECRET_987";
const SECRET_BEARER_TOKEN: &str = "DISCORD_TOKEN_RAW_XYZ789";
const SECRET_PRESET_WEBHOOK: &str =
    "https://discord.com/api/webhooks/987654321/PRESET_WEBHOOK_SECRET_DEF456";
const SECRET_PRESET_LINK: &str =
    "https://www.roblox.com/games/1818/Bee-Swarm-Simulator?privateServerLinkCode=PRESET_LINK_SECRET_654";
const SECRET_PRESET_BEARER: &str = "PRESET_TOKEN_RAW_UVW321";

fn secret_config_yaml() -> String {
    format!(
        r#"schema_version: 1
join:
  private_server_link: "{SECRET_PRIVATE_LINK}"
discord:
  enabled: true
  webhook_url: "{SECRET_WEBHOOK}"
  bot_prefix: "Bearer {SECRET_BEARER_TOKEN}"
presets:
  Squad:
    join:
      private_server_link: "{SECRET_PRESET_LINK}"
    discord:
      enabled: true
      webhook_url: "{SECRET_PRESET_WEBHOOK}"
      bot_prefix: "Bearer {SECRET_PRESET_BEARER}"
"#
    )
}

const ALL_RAW_SECRETS: [&str; 6] = [
    "WEBHOOK_SECRET_ABC123",
    "PRIVATE_LINK_SECRET_987",
    "DISCORD_TOKEN_RAW_XYZ789",
    "PRESET_WEBHOOK_SECRET_DEF456",
    "PRESET_LINK_SECRET_654",
    "PRESET_TOKEN_RAW_UVW321",
];

// ---------------------------------------------------------------------------
// Preserved M0 tests
// ---------------------------------------------------------------------------

#[test]
fn doctor_reports_safe_defaults() {
    let output = bin().arg("doctor").output().unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("NectarPilot"));
    assert!(stdout.contains("dry_run=true"));
    assert!(stdout.contains("telemetry_enabled=false"));
}

#[test]
fn validates_repo_config_and_pattern() {
    let config = repo_root().join("config/default.yaml");
    let output = bin()
        .args(["validate-config"])
        .arg(&config)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("valid: true"));

    let pattern = repo_root().join("config/patterns/forage_loop.yaml");
    let output = bin()
        .args(["validate-pattern"])
        .arg(&pattern)
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("expanded_steps: 12"));
}

#[test]
fn simulate_and_relay_demo_run_offline() {
    let output = bin().args(["simulate", "--ticks", "4"]).output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("dry_run=true"));
    assert!(stdout.contains("selections=4"));

    let output = bin().arg("relay-demo").output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("pending_approval"));
    assert!(stdout.contains("disallowed command"));
}

// ---------------------------------------------------------------------------
// Wave 3 CLI tests
// ---------------------------------------------------------------------------

#[test]
fn doctor_reports_wave3_capabilities_and_json() {
    let output = bin().arg("doctor").output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Built-in profiles: 5"));
    assert!(stdout.contains("Token classes: 67"));
    assert!(stdout.contains("Built-in Lua patterns: 13"));
    assert!(stdout.contains("Vision/OCR:"));
    assert!(stdout.contains("ocr=glyph-5x7"));
    assert!(stdout.contains("Platform backends:"));

    let output = bin().args(["doctor", "--json"]).output().unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(parsed["name"], "nectarpilot");
    assert_eq!(parsed["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(parsed["config_valid"], true);
    assert_eq!(parsed["builtin_profiles"], 5);
    assert_eq!(parsed["token_classes"], 67);
    assert_eq!(parsed["builtin_lua_patterns"], 13);
    assert_eq!(parsed["vision"]["ocr"], "glyph-5x7");
    assert!(parsed["platform_backends"].as_array().unwrap().len() >= 4);
    assert_eq!(parsed["safety"]["dry_run"], true);
    assert_eq!(parsed["safety"]["telemetry_enabled"], false);
}

#[test]
fn plan_legacy_and_studio_schedules_work() {
    let output = bin().args(["plan", "--horizon-minutes", "60"]).output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Planter schedule"));
    assert!(stdout.contains("actions="));

    let output = bin()
        .args(["plan", "--horizon-minutes", "120", "--studio"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Planter Studio schedule"));
    assert!(stdout.contains("items="));
}

#[test]
fn lua_check_accepts_builtin_and_rejects_os_execute() {
    let pattern = repo_root().join("config/patterns/lua/pine_tree.lua");
    let output = bin().args(["lua-check"]).arg(&pattern).output().unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("valid: true"));
    assert!(stdout.contains("name: Pine Tree"));
    assert!(stdout.contains("dimensions:"));
    assert!(stdout.contains("settings:"));
    assert!(stdout.contains("expanded_steps:"));

    let output = bin()
        .args(["lua-check", "--json"])
        .arg(&pattern)
        .output()
        .unwrap();
    assert!(output.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(parsed["valid"], true);
    assert_eq!(parsed["name"], "Pine Tree");
    assert!(parsed["settings"].is_object());
    assert!(parsed["expanded_steps"].as_u64().unwrap() > 0);

    let temp = TempDir::new("lua-unsafe");
    let unsafe_path = temp.file("unsafe.lua");
    fs::write(
        &unsafe_path,
        "SetName(\"Unsafe Pattern\")\nos.execute(\"whoami\")\n",
    )
    .unwrap();
    let output = bin().args(["lua-check"]).arg(&unsafe_path).output().unwrap();
    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("disallowed"), "stderr: {stderr}");
    assert!(stderr.contains("os"), "stderr: {stderr}");

    let output = bin()
        .args(["lua-check", "--json"])
        .arg(&unsafe_path)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(parsed["valid"], false);
    assert!(parsed["error"].as_str().unwrap().contains("disallowed"));
}

#[test]
fn calibrate_mock_lists_windows_and_recommended_yaml() {
    let output = bin().args(["calibrate", "--mock"]).output().unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("source=mock"));
    assert!(stdout.contains("Roblox"));
    assert!(stdout.contains("window-wgc"));
    assert!(stdout.contains("bitblt"));
    assert!(stdout.contains("capture:"));
    assert!(stdout.contains("preferred_capture_mode: auto"));
    assert!(stdout.contains("dry_run: true"));

    let output = bin()
        .args(["calibrate", "--mock", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(parsed["source"], "mock");
    assert_eq!(parsed["window_count"], 1);
    assert_eq!(parsed["windows"][0]["title"], "Roblox");
    let modes: Vec<&str> = parsed["capture_modes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(modes.contains(&"window-wgc"));
    assert!(modes.contains(&"bitblt"));
    assert!(parsed["recommended_yaml"]
        .as_str()
        .unwrap()
        .contains("dry_run: true"));
}

#[test]
fn capture_dry_run_writes_local_ppm_and_runs_vision_probes() {
    let temp = TempDir::new("capture");
    let out_path = temp.file("frame.ppm");
    let output = bin()
        .args(["capture", "--dry-run", "--out"])
        .arg(&out_path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("dry_run=true"));
    assert!(stdout.contains("Detections:"));
    assert!(stdout.contains("OCR probe"));

    let bytes = fs::read(&out_path).unwrap();
    assert!(bytes.starts_with(b"P6\n320 200\n255\n"));
    assert_eq!(
        bytes.len(),
        "P6\n320 200\n255\n".len() + 320 * 200 * 3
    );

    let output = bin()
        .args(["capture", "--dry-run", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(parsed["dry_run"], true);
    assert_eq!(parsed["width"], 320);
    assert_eq!(parsed["height"], 200);
    assert!(parsed["detections"].as_u64().unwrap() >= 4);
    assert_eq!(parsed["ocr_engine"], "glyph-5x7");
    assert!(parsed["ocr_probe"]["regions"].as_u64().unwrap() >= 1);
    assert!(parsed["ocr_probe"]["recognized"]
        .as_str()
        .unwrap()
        .contains("NECTAR"));
}

#[test]
fn run_dry_run_records_ticks_and_replay_reads_them_deterministically() {
    let temp = TempDir::new("run-replay");
    let record_path = temp.file("gather.jsonl");
    let output = bin()
        .args([
            "run",
            "--dry-run",
            "--ticks",
            "6",
            "--profile",
            "blue",
            "--field",
            "clover",
            "--record",
        ])
        .arg(&record_path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("dry_run=true"));
    assert!(stdout.contains("ticks=6"));
    assert!(stdout.contains("field=clover"));

    let text = fs::read_to_string(&record_path).unwrap();
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    assert_eq!(lines.len(), 6);
    for line in &lines {
        let parsed: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(parsed["field"], "clover");
        assert!(parsed["tick"].as_u64().unwrap() >= 1);
    }

    let output = bin().args(["replay"]).arg(&record_path).output().unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let first_replay = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(first_replay.contains("Replay:"));
    assert!(first_replay.contains("ticks=6/6"));
    assert!(first_replay.contains("tick 1:"));
    assert!(first_replay.contains("tick 6:"));
    assert!(first_replay.contains("field=clover"));
    assert!(first_replay.contains("detections="));
    assert!(first_replay.contains("pick="));
    assert!(first_replay.contains("score="));
    assert!(first_replay.contains("reason="));
    assert!(first_replay.contains("action="));

    let output = bin().args(["replay"]).arg(&record_path).output().unwrap();
    assert!(output.status.success());
    assert_eq!(first_replay, String::from_utf8_lossy(&output.stdout));

    let output = bin()
        .args(["replay"])
        .arg(&record_path)
        .args(["--max-ticks", "2", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(parsed["total_ticks"], 6);
    assert_eq!(parsed["replayed_ticks"], 2);
    assert_eq!(parsed["ticks"].as_array().unwrap().len(), 2);
}

#[test]
fn run_live_requires_acknowledge_risk() {
    let output = bin()
        .args(["run", "--live", "--ticks", "2"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--acknowledge-risk"), "stderr: {stderr}");
    assert!(stderr.contains("--live"), "stderr: {stderr}");
}

#[test]
fn serve_enforces_loopback_and_reports_plan() {
    let output = bin()
        .args(["serve", "--bind", "0.0.0.0", "--check"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("loopback"), "stderr: {stderr}");
    assert!(stderr.contains("0.0.0.0"), "stderr: {stderr}");

    let output = bin()
        .args(["serve", "--bind", "127.0.0.1", "--check"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("http://127.0.0.1:39124"));
    assert!(stdout.contains("mcp: disabled"));
    assert!(stdout.contains("check: OK"));

    let output = bin()
        .args([
            "serve",
            "--bind",
            "127.0.0.1",
            "--mcp",
            "--mcp-port",
            "38555",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("http://127.0.0.1:39124"));
    assert!(stdout.contains("http://127.0.0.1:38555/mcp"));
    assert!(stdout.contains("Run IPC server host via Gate 3 wiring (nectarpilot_ipc::start_ipc_server)"));
}

#[test]
fn relay_server_loopback_gate_and_check_modes() {
    let output = bin()
        .args([
            "relay-server",
            "--bind",
            "0.0.0.0",
            "--check",
            "--psk",
            "testcode123",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("loopback"), "stderr: {stderr}");
    assert!(stderr.contains("--allow-lan"), "stderr: {stderr}");
    assert!(stderr.contains("0.0.0.0"), "stderr: {stderr}");

    let output = bin()
        .args([
            "relay-server",
            "--bind",
            "127.0.0.1",
            "--check",
            "--psk",
            "testcode123",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("check: OK"));
    assert!(stdout.contains("127.0.0.1:39123"));
    assert!(stdout.contains("policy: approval"));
    assert!(stdout.contains("AEAD-encrypted TCP"));

    let output = bin()
        .args([
            "relay-server",
            "--bind",
            "0.0.0.0",
            "--allow-lan",
            "--check",
            "--psk",
            "testcode123",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("0.0.0.0:39123"));
    assert!(stdout.contains("LAN allowed via --allow-lan"));
    assert!(stdout.contains("check: OK"));
    assert!(!stdout.contains("testcode123"));

    let output = bin()
        .args([
            "relay-server",
            "--bind",
            "127.0.0.1",
            "--self-hosted",
            "--check",
            "--psk",
            "hosttoken123",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Self-hosted relay server plan"));
    assert!(stdout.contains("ws: http://127.0.0.1:39123/ws/relay"));
    assert!(stdout.contains("check: OK"));

    let output = bin()
        .args(["relay-server", "--bind", "127.0.0.1", "--check"])
        .output()
        .unwrap();
    assert!(output.status.success());

    let output = bin()
        .args([
            "relay-server",
            "--bind",
            "127.0.0.1",
            "--check",
            "--psk",
            "abc",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--psk"), "stderr: {stderr}");

    let output = bin()
        .args([
            "relay-server",
            "--bind",
            "127.0.0.1",
            "--check",
            "--policy",
            "bogus",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--policy"), "stderr: {stderr}");
}

#[test]
fn export_preset_scrubs_all_secrets_and_supports_fallback_default() {
    let temp = TempDir::new("export-preset");
    let config_path = temp.file("config-with-secrets.yaml");
    fs::write(&config_path, secret_config_yaml()).unwrap();

    let out = temp.file("squad.yaml");
    let output = bin()
        .arg("--config")
        .arg(&config_path)
        .args(["export-preset", "Squad", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("redacted"));

    let exported = fs::read_to_string(&out).unwrap();
    assert!(exported.contains("[REDACTED]"));
    assert!(!exported.contains("discord.com/api/webhooks"));
    assert!(!exported.contains("privateServerLinkCode="));
    for secret in ALL_RAW_SECRETS {
        assert!(!exported.contains(secret), "leaked secret: {secret}");
    }
    assert!(exported.matches("[REDACTED]").count() >= 3);

    // Sanitized output remains a valid, re-importable preset document.
    let imported = nectarpilot_core::import_preset_yaml(&exported).unwrap();
    assert_eq!(imported.join.private_server_link, "[REDACTED]");
    assert_eq!(imported.discord.webhook_url, "[REDACTED]");
    assert!(imported.discord.bot_prefix.contains("[REDACTED]"));

    let missing_out = temp.file("missing.yaml");
    let output = bin()
        .arg("--config")
        .arg(&config_path)
        .args(["export-preset", "Missing", "--out"])
        .arg(&missing_out)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--fallback-default"), "stderr: {stderr}");
    assert!(!missing_out.exists());

    let output = bin()
        .arg("--config")
        .arg(&config_path)
        .args(["export-preset", "Missing", "--fallback-default", "--out"])
        .arg(&missing_out)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let fallback = fs::read_to_string(&missing_out).unwrap();
    assert!(fallback.contains("[REDACTED]"));
    assert!(nectarpilot_core::import_preset_yaml(&fallback).is_ok());
}

#[test]
fn diagnostics_bundle_is_local_redacted_and_complete() {
    let temp = TempDir::new("diagnostics");
    let config_path = temp.file("config-with-secrets.yaml");
    fs::write(&config_path, secret_config_yaml()).unwrap();
    let out_dir = temp.file("bundle");

    let output = bin()
        .arg("--config")
        .arg(&config_path)
        .args(["diagnostics", "--out"])
        .arg(&out_dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("NO data was uploaded"));
    assert!(stdout.contains("redacted"));

    let config_file = out_dir.join("config_redacted.yaml");
    let system_file = out_dir.join("system.json");
    let manifest_file = out_dir.join("manifest.json");
    assert!(config_file.is_file());
    assert!(system_file.is_file());
    assert!(manifest_file.is_file());

    let redacted_config = fs::read_to_string(&config_file).unwrap();
    let system_text = fs::read_to_string(&system_file).unwrap();
    let manifest_text = fs::read_to_string(&manifest_file).unwrap();

    assert!(redacted_config.contains("[REDACTED]"));
    assert!(!redacted_config.contains("discord.com/api/webhooks"));
    assert!(!redacted_config.contains("privateServerLinkCode="));
    for secret in ALL_RAW_SECRETS {
        assert!(
            !redacted_config.contains(secret),
            "config_redacted leaked secret: {secret}"
        );
        assert!(
            !system_text.contains(secret),
            "system.json leaked secret: {secret}"
        );
        assert!(
            !manifest_text.contains(secret),
            "manifest.json leaked secret: {secret}"
        );
    }

    let system: serde_json::Value = serde_json::from_str(&system_text).unwrap();
    assert_eq!(system["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(system["token_classes"], 67);
    assert_eq!(system["builtin_profiles"], 5);
    assert_eq!(system["builtin_lua_patterns"], 13);
    assert!(system["platform_backends"].as_array().unwrap().len() >= 4);
    assert_eq!(system["vision"]["ocr"], "glyph-5x7");
    assert!(system["vision"]["ocr_available"].as_bool().unwrap());
    assert!(!system["os"].as_str().unwrap().is_empty());
    assert!(!system["arch"].as_str().unwrap().is_empty());

    let manifest: serde_json::Value = serde_json::from_str(&manifest_text).unwrap();
    assert_eq!(manifest["redaction_applied"], true);
    assert!(!manifest["generated_at"].as_str().unwrap().is_empty());
    let files: Vec<&str> = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(files.contains(&"config_redacted.yaml"));
    assert!(files.contains(&"system.json"));
    assert!(files.contains(&"manifest.json"));
}
