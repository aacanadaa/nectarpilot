use std::path::PathBuf;
use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_nectarpilot"))
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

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
