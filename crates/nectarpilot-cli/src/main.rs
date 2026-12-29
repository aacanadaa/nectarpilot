use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand};
use nectarpilot_core::config::PlanterConfig;
use nectarpilot_core::{
    builtin_profile, builtin_profiles, default_token_registry, export_sanitized_preset,
    planter_config_to_studio, redact_secrets, redact_string_secrets, ActiveBuff, AppConfig,
    GatherState, HiveColor, MovementProfile, PlanterPlanner, PlanterRuntimeState,
    PlanterScheduleAction, PlanterSolver, Point, PresetConfig, PriorityScorer,
};
use nectarpilot_engine::AutomationEngine;
use nectarpilot_platform::{
    backend_statuses, CaptureBackend, DryRunInput, InputBackend, MockWindowLocator, StaticCapture,
    WindowLocator,
};
use nectarpilot_relay::{
    generate_host_token, validate_psk, Envelope, JoinPolicy, LocalRelayBindConfig, LocalRelayHub,
    LocalRelayServer, RelayMessage, Role, SelfHostedRelayConfig, SelfHostedRelayServer,
    PROTOCOL_VERSION,
};
use nectarpilot_script::{
    builtin_lua_patterns, GatherRecording, LuaBudget, LuaPatternContext, LuaSandbox, PatternPlan,
};
use nectarpilot_vision::{
    demo_scene, synthetic_text_frame, ColorBlobDetector, Detector, GlyphOcrEngine, ModelRegistry,
    OcrEngine, RgbFrame, DEMO_HEIGHT, DEMO_WIDTH,
};
use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Parser)]
#[command(
    name = "nectarpilot",
    version,
    about = "NectarPilot — local-first, open-source, clean-room Bee Swarm Simulator macro"
)]
struct Cli {
    /// Path to the YAML configuration file.
    #[arg(
        long,
        global = true,
        default_value = "config/default.yaml",
        env = "NECTARPILOT_CONFIG"
    )]
    config: PathBuf,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Print build, capability, safety-default, and backend status information.
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Load and validate a configuration file.
    ValidateConfig { path: Option<PathBuf> },
    /// Write a default configuration file.
    ConfigInit {
        #[arg(long)]
        path: Option<PathBuf>,
        #[arg(long)]
        force: bool,
    },
    /// Validate and expand a declarative pattern plan.
    ValidatePattern { path: PathBuf },
    /// Run a deterministic detection/scoring dry-run over synthetic frames.
    Simulate {
        #[arg(long, default_value_t = 24)]
        ticks: u32,
    },
    /// Print a sample planter schedule (legacy planner or Planter Studio solver).
    Plan {
        #[arg(long, default_value_t = 240)]
        horizon_minutes: u32,
        #[arg(long)]
        studio: bool,
    },
    /// Exercise the in-memory relay policy engine (no sockets are opened).
    RelayDemo,
    /// Print the path to the static local dashboard preview.
    DashboardPath,
    /// Validate and expand a sandboxed Lua 5.4 pattern.
    LuaCheck {
        path: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Inspect game windows and print a recommended capture calibration.
    Calibrate {
        #[arg(long)]
        mock: bool,
        #[arg(long)]
        json: bool,
    },
    /// Capture one frame and run color-blob detection plus an OCR probe.
    Capture {
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        native: bool,
        #[arg(long)]
        json: bool,
    },
    /// Run the automation engine (dry-run by default; live requires --acknowledge-risk).
    Run {
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        live: bool,
        #[arg(long)]
        acknowledge_risk: bool,
        #[arg(long, default_value_t = 12)]
        ticks: u32,
        #[arg(long)]
        record: Option<PathBuf>,
        #[arg(long)]
        profile: Option<String>,
        #[arg(long, default_value = "sunflower")]
        field: String,
        #[arg(long)]
        json: bool,
    },
    /// Plan (and, after Gate 3 wiring, start) the loopback-only IPC server.
    Serve {
        #[arg(long, default_value = "127.0.0.1")]
        bind: String,
        #[arg(long, default_value_t = 39124)]
        port: u16,
        #[arg(long)]
        mcp: bool,
        #[arg(long, default_value_t = 38472)]
        mcp_port: u16,
        #[arg(long)]
        check: bool,
    },
    /// Run the local AEAD TCP relay server or the self-hosted HTTP/WS relay.
    RelayServer {
        #[arg(long, default_value = "127.0.0.1")]
        bind: String,
        #[arg(long, default_value_t = 39123)]
        port: u16,
        #[arg(long)]
        allow_lan: bool,
        #[arg(long, default_value = "approval")]
        policy: String,
        #[arg(long)]
        self_hosted: bool,
        #[arg(long)]
        psk: Option<String>,
        #[arg(long)]
        check: bool,
    },
    /// Replay a recorded gather JSONL file deterministically.
    Replay {
        recording: PathBuf,
        #[arg(long)]
        max_ticks: Option<u32>,
        #[arg(long)]
        json: bool,
    },
    /// Export a sanitized preset YAML with all secrets redacted.
    ExportPreset {
        name: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        fallback_default: bool,
    },
    /// Write a local, redacted diagnostic bundle (zero network uploads).
    Diagnostics {
        #[arg(long)]
        out: PathBuf,
    },
}

struct CaptureOptions {
    dry_run: bool,
    out: Option<PathBuf>,
    native: bool,
    json: bool,
}

struct RunOptions {
    config_path: PathBuf,
    dry_run: bool,
    live: bool,
    acknowledge_risk: bool,
    ticks: u32,
    record: Option<PathBuf>,
    profile: Option<String>,
    field: String,
    json: bool,
}

struct ServeOptions {
    bind: String,
    port: u16,
    mcp: bool,
    mcp_port: u16,
    check: bool,
}

struct RelayServerOptions {
    bind: String,
    port: u16,
    allow_lan: bool,
    policy: String,
    self_hosted: bool,
    psk: Option<String>,
    check: bool,
}

fn main() -> Result<()> {
    let Cli { config, command } = Cli::parse();
    match command {
        Commands::Doctor { json } => run_doctor(json),
        Commands::ValidateConfig { path } => {
            let path = path.unwrap_or(config);
            run_validate_config(&path)
        }
        Commands::ConfigInit { path, force } => {
            let path = path.unwrap_or(config);
            run_config_init(&path, force)
        }
        Commands::ValidatePattern { path } => run_validate_pattern(&path),
        Commands::Simulate { ticks } => run_simulate(ticks),
        Commands::Plan {
            horizon_minutes,
            studio,
        } => run_plan(horizon_minutes, studio),
        Commands::RelayDemo => run_relay_demo(),
        Commands::DashboardPath => run_dashboard_path(),
        Commands::LuaCheck { path, json } => run_lua_check(&path, json),
        Commands::Calibrate { mock, json } => run_calibrate(mock, json),
        Commands::Capture {
            dry_run,
            out,
            native,
            json,
        } => run_capture(CaptureOptions {
            dry_run,
            out,
            native,
            json,
        }),
        Commands::Run {
            dry_run,
            live,
            acknowledge_risk,
            ticks,
            record,
            profile,
            field,
            json,
        } => run_engine(RunOptions {
            config_path: config,
            dry_run,
            live,
            acknowledge_risk,
            ticks,
            record,
            profile,
            field,
            json,
        }),
        Commands::Serve {
            bind,
            port,
            mcp,
            mcp_port,
            check,
        } => run_serve(
            &config,
            ServeOptions {
                bind,
                port,
                mcp,
                mcp_port,
                check,
            },
        ),
        Commands::RelayServer {
            bind,
            port,
            allow_lan,
            policy,
            self_hosted,
            psk,
            check,
        } => run_relay_server(
            &config,
            RelayServerOptions {
                bind,
                port,
                allow_lan,
                policy,
                self_hosted,
                psk,
                check,
            },
        ),
        Commands::Replay {
            recording,
            max_ticks,
            json,
        } => run_replay(&recording, max_ticks, json),
        Commands::ExportPreset {
            name,
            out,
            fallback_default,
        } => run_export_preset(&config, &name, &out, fallback_default),
        Commands::Diagnostics { out } => run_diagnostics(&config, &out),
    }
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn load_effective_config(path: &Path) -> Result<AppConfig> {
    if path.exists() {
        AppConfig::load(path).with_context(|| format!("failed to load config {}", path.display()))
    } else if is_default_config_path(path) {
        Ok(AppConfig::default())
    } else {
        bail!("config file not found: {}", path.display())
    }
}

fn is_default_config_path(path: &Path) -> bool {
    let normalized = path.to_string_lossy().replace('\\', "/");
    matches!(
        normalized.as_str(),
        "config/default.yaml" | "./config/default.yaml"
    )
}

fn write_file_creating_parents(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
        }
    }
    std::fs::write(path, bytes).with_context(|| format!("failed to write {}", path.display()))
}

fn parse_ip_or_localhost(flag: &str, raw: &str) -> Result<IpAddr> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("localhost") {
        return Ok(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
    trimmed.parse::<IpAddr>().map_err(|_| {
        anyhow!("invalid {flag} address {raw:?}: expected an IPv4/IPv6 address or 'localhost'")
    })
}

fn parse_loopback_only(flag: &str, raw: &str) -> Result<IpAddr> {
    let ip = parse_ip_or_localhost(flag, raw)?;
    if !ip.is_loopback() {
        bail!(
            "{flag} {raw} is not a loopback address; refusing non-loopback bind (loopback-only service, use 127.0.0.1 or localhost)"
        );
    }
    Ok(ip)
}

fn parse_relay_bind(raw: &str, allow_lan: bool) -> Result<IpAddr> {
    let ip = parse_ip_or_localhost("relay-server --bind", raw)?;
    if !allow_lan && !ip.is_loopback() {
        bail!(
            "refusing non-loopback relay-server --bind {raw}: loopback is required unless --allow-lan is explicitly passed"
        );
    }
    Ok(ip)
}

fn validate_port(flag: &str, port: u16) -> Result<()> {
    if port < 1024 {
        bail!("{flag} must be between 1024 and 65535 (got {port})");
    }
    Ok(())
}

fn format_http_url(ip: IpAddr, port: u16) -> String {
    match ip {
        IpAddr::V4(addr) => format!("http://{addr}:{port}"),
        IpAddr::V6(addr) => format!("http://[{addr}]:{port}"),
    }
}

fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .map(|value| {
            value == "1"
                || value.eq_ignore_ascii_case("true")
                || value.eq_ignore_ascii_case("yes")
                || value.eq_ignore_ascii_case("on")
        })
        .unwrap_or(false)
}

fn model_registry_status(config: &AppConfig) -> String {
    match ModelRegistry::load_manifest(Path::new(&config.vision.model_dir)) {
        Ok(registry) => format!("{} model(s) registered", registry.len()),
        Err(_) => "no local model manifest (color-blob + glyph-5x7 fallback active)".to_owned(),
    }
}

// ---------------------------------------------------------------------------
// M0 commands (preserved + expanded)
// ---------------------------------------------------------------------------

fn run_doctor(json_output: bool) -> Result<()> {
    let config = AppConfig::default();
    config
        .validate()
        .context("built-in default config invalid")?;
    let profiles = builtin_profiles();
    let token_classes = default_token_registry();
    let lua_patterns = builtin_lua_patterns();
    let backends = backend_statuses();
    let detector_classes = ColorBlobDetector::demo_classes().len();
    let model_status = model_registry_status(&config);

    if json_output {
        let backends_json: Vec<Value> = backends
            .iter()
            .map(|backend| {
                json!({
                    "name": backend.name,
                    "state": backend.state,
                    "notes": backend.notes,
                })
            })
            .collect();
        let output = json!({
            "name": "nectarpilot",
            "version": env!("CARGO_PKG_VERSION"),
            "mode": "clean-room Wave 3 CLI — dry-run by default, loopback-only services, no telemetry",
            "config_valid": true,
            "config_summary": config.summary(),
            "builtin_profiles": profiles.len(),
            "token_classes": token_classes.len(),
            "builtin_lua_patterns": lua_patterns.len(),
            "vision": {
                "detector": &config.vision.backend,
                "detector_demo_classes": detector_classes,
                "ocr": "glyph-5x7",
                "ocr_available": true,
                "model_registry": model_status,
            },
            "platform_backends": backends_json,
            "safety": {
                "dry_run": config.capture.dry_run,
                "dry_run_default": config.safety.dry_run_default,
                "relay_loopback_only": !config.relay.allow_lan,
                "remote_enabled": config.remote.enabled,
                "telemetry_enabled": config.telemetry.enabled,
            },
        });
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    println!("NectarPilot {}", env!("CARGO_PKG_VERSION"));
    println!("Mode: clean-room Wave 3 CLI — dry-run by default, loopback-only services, no telemetry");
    println!("Built-in default config: OK");
    println!("  {}", config.summary());
    println!("Built-in profiles: {}", profiles.len());
    println!("Token classes: {}", token_classes.len());
    println!("Built-in Lua patterns: {}", lua_patterns.len());
    println!(
        "Vision/OCR: detector={} ({} demo classes), ocr=glyph-5x7 (available), models={}",
        config.vision.backend, detector_classes, model_status
    );
    println!("Platform backends:");
    for backend in &backends {
        println!(
            "  {:<8} {:<11} {}",
            backend.name, backend.state, backend.notes
        );
    }
    println!(
        "Safety defaults: dry_run={}, relay_loopback_only={}, remote_enabled={}, telemetry_enabled={}",
        config.capture.dry_run,
        !config.relay.allow_lan,
        config.remote.enabled,
        config.telemetry.enabled
    );
    Ok(())
}

fn run_validate_config(path: &Path) -> Result<()> {
    let config = AppConfig::load(path)
        .with_context(|| format!("failed to load config {}", path.display()))?;
    println!("config: {}", path.display());
    println!("valid: true");
    println!("  {}", config.summary());
    Ok(())
}

fn run_config_init(path: &Path, force: bool) -> Result<()> {
    if path.exists() && !force {
        bail!(
            "{} already exists (pass --force to overwrite)",
            path.display()
        );
    }
    AppConfig::write_default(path)?;
    println!("wrote default config to {}", path.display());
    Ok(())
}

fn run_validate_pattern(path: &Path) -> Result<()> {
    let plan = PatternPlan::load(path)
        .with_context(|| format!("failed to load pattern plan {}", path.display()))?;
    let flat = plan.expand()?;
    println!("pattern: {}", plan.name);
    println!(
        "tags: {}",
        if plan.tags.is_empty() {
            "-".to_owned()
        } else {
            plan.tags.join(",")
        }
    );
    println!("valid: true");
    println!("top_level_steps: {}", plan.steps.len());
    println!("expanded_steps: {}", flat.len());
    println!(
        "limits: max_steps={} max_repeat={} max_sleep_ms={} max_depth={}",
        plan.limits.max_steps,
        plan.limits.max_repeat,
        plan.limits.max_sleep_ms,
        plan.limits.max_depth
    );
    Ok(())
}

fn run_simulate(ticks: u32) -> Result<()> {
    let ticks = ticks.max(1);
    let detector = ColorBlobDetector::new(ColorBlobDetector::demo_classes());
    let profile = MovementProfile::for_mode(HiveColor::Blue, "balanced");
    let scorer = PriorityScorer::new(profile);
    let origin = Point::new(DEMO_WIDTH as f32 / 2.0, DEMO_HEIGHT as f32 / 2.0);
    let state = GatherState {
        field: "meadow".to_owned(),
        hive: Some(HiveColor::Blue),
        backpack_percent: 42.0,
        buffs: vec![ActiveBuff {
            name: "honey_made".to_owned(),
            multiplier: 1.25,
            remaining_seconds: 45.0,
        }],
        active_target: None,
    };

    let mut input = DryRunInput::new(20_000);
    let mut total_detections = 0usize;
    let mut selections = 0usize;
    let mut last_pick = "-".to_owned();

    println!("Synthetic dry-run simulation (no screen capture, no OS input)");
    for tick in 0..ticks {
        let frame = demo_scene(tick);
        let detections = detector.detect(&frame);
        total_detections += detections.len();

        if let Some((index, score)) = scorer.select_best(&detections, origin, &state) {
            let target = &detections[index];
            input.move_to(target.centroid.x, target.centroid.y)?;
            selections += 1;
            last_pick = score.class_id.clone();
            if tick < 6 || tick + 1 == ticks {
                println!(
                    "  tick {:>3}: detections={:<2} pick={:<10} score={:.2} target=({:.1},{:.1})",
                    tick,
                    detections.len(),
                    score.class_id,
                    score.final_score,
                    target.centroid.x,
                    target.centroid.y
                );
            }
        } else if tick < 6 || tick + 1 == ticks {
            println!(
                "  tick {:>3}: detections={:<2} pick=none",
                tick,
                detections.len()
            );
        }
    }

    println!("Simulation complete: dry_run=true");
    println!(
        "  ticks={ticks} total_detections={total_detections} selections={selections} recorded_actions={} last_pick={last_pick}",
        input.len()
    );
    Ok(())
}

fn run_plan(horizon_minutes: u32, studio: bool) -> Result<()> {
    let horizon = horizon_minutes.clamp(5, 1440);
    let config = PlanterConfig {
        enabled: true,
        max_planters: 2,
        horizon_minutes: horizon,
        tracks: PlanterPlanner::sample_tracks(),
    };

    if studio {
        let studio_config = planter_config_to_studio(&config);
        let schedule = PlanterSolver::solve(
            &studio_config,
            &PlanterRuntimeState::default(),
            horizon,
        )
        .map_err(|error| anyhow!("planter studio solver failed: {error}"))?;
        println!(
            "Planter Studio schedule (horizon {}m, items={}, max_slots_used={}, schedules={})",
            schedule.horizon_minutes,
            schedule.items.len(),
            schedule.max_slots_used,
            studio_config.loot_schedules.len()
        );
        for item in schedule.items.iter().take(40) {
            let action = match item.action {
                PlanterScheduleAction::Plant => "plant",
                PlanterScheduleAction::Harvest => "harvest",
                PlanterScheduleAction::Loot => "loot",
            };
            println!(
                "  [{:>3}m] {:<7} planter={:<10} field={:<12} nectar={:?} slot={} score={:.2} reason={}",
                item.at_minute,
                action,
                item.planter.id(),
                item.field,
                item.nectar,
                item.slot,
                item.score,
                item.reason
            );
        }
        if schedule.items.len() > 40 {
            println!("  ... {} more items", schedule.items.len() - 40);
        }
        for warning in &schedule.warnings {
            println!("  warning: {warning}");
        }
        return Ok(());
    }

    let actions = PlanterPlanner::build(&config)?;
    println!(
        "Planter schedule (horizon {}m, max_planters={}, actions={})",
        config.horizon_minutes,
        config.max_planters,
        actions.len()
    );
    for action in actions.iter().take(40) {
        let kind = match action.action {
            nectarpilot_core::PlanterActionKind::Plant => "plant",
            nectarpilot_core::PlanterActionKind::Harvest => "harvest",
        };
        println!(
            "  [{:>3}m] {:<7} planter={:<5} field={:<6} track={}",
            action.at_minute, kind, action.planter, action.field, action.track_id
        );
    }
    if actions.len() > 40 {
        println!("  ... {} more actions", actions.len() - 40);
    }
    Ok(())
}

fn describe(message: &RelayMessage) -> String {
    match message {
        RelayMessage::Register { identity, role, .. } => {
            format!("register identity={identity} role={role:?}")
        }
        RelayMessage::Registered {
            member_id,
            relay_name,
            role,
        } => format!("registered member_id={member_id} relay={relay_name} role={role:?}"),
        RelayMessage::PendingApproval { request_id } => {
            format!("pending_approval request_id={request_id}")
        }
        RelayMessage::SetRole { role } => format!("set_role role={role:?}"),
        RelayMessage::Heartbeat { field } => format!("heartbeat field={field:?}"),
        RelayMessage::FieldRedirect { field, reason } => {
            format!("field_redirect field={field} reason={reason}")
        }
        RelayMessage::Command { action } => format!("command action={action}"),
        RelayMessage::Ack { request_id } => format!("ack request_id={request_id}"),
        RelayMessage::Error { code, message } => format!("error code={code} message={message}"),
        RelayMessage::SetRoleAck { role, ok } => format!("set_role_ack role={role:?} ok={ok}"),
        RelayMessage::Status {
            identity,
            role,
            status,
            field,
            ..
        } => format!("status identity={identity} role={role:?} status={status} field={field:?}"),
        RelayMessage::Subscribe { topics } => format!("subscribe topics={topics:?}"),
        RelayMessage::AltAction {
            slot,
            field,
            use_default,
        } => format!("alt_action slot={slot} field={field} use_default={use_default}"),
        RelayMessage::Mondo { identity, instance } => {
            format!("mondo identity={identity} instance={instance}")
        }
        RelayMessage::TadSync {
            main_identity,
            boosted_field,
            glitter_active,
        } => format!(
            "tad_sync main={main_identity} field={boosted_field:?} glitter={glitter_active}"
        ),
        RelayMessage::VicDetect { identities, field } => {
            format!("vic_detect field={field} identities={identities:?}")
        }
        RelayMessage::SearchedServer {
            instance,
            found_vic,
            night,
        } => format!("searched_server instance={instance} found_vic={found_vic} night={night}"),
    }
}

fn register(identity: &str, role: Role, join_code: &str) -> Envelope {
    Envelope {
        protocol_version: PROTOCOL_VERSION,
        from: identity.to_owned(),
        to: None,
        message: RelayMessage::Register {
            identity: identity.to_owned(),
            role,
            join_code: join_code.to_owned(),
        },
    }
}

fn print_replies(label: &str, replies: &[Envelope]) {
    if replies.is_empty() {
        println!("  {label}: (no messages)");
        return;
    }
    for reply in replies {
        println!(
            "  {label}: -> {:<6} {}",
            reply.to.as_deref().unwrap_or("*"),
            describe(&reply.message)
        );
    }
}

fn run_relay_demo() -> Result<()> {
    let mut hub = LocalRelayHub::new("demo-relay", JoinPolicy::Approval, 4, 42);
    println!(
        "In-memory relay demo (no sockets/TLS yet; policy={:?}, join_code={})",
        hub.policy(),
        hub.join_code()
    );
    let code = hub.join_code().to_owned();

    let replies = hub.handle(register("main", Role::Main, &code));
    print_replies("register main", &replies);
    let request_id = hub.pending()[0].request_id.clone();
    print_replies("approve main", &hub.approve(&request_id)?);

    let replies = hub.handle(register("alt1", Role::Search, &code));
    print_replies("register alt1", &replies);
    let request_id = hub.pending()[0].request_id.clone();
    print_replies("approve alt1", &hub.approve(&request_id)?);

    let replies = hub.handle(register("alt2", Role::Alt, &code));
    print_replies("register alt2", &replies);
    let request_id = hub.pending()[0].request_id.clone();
    print_replies("deny alt2", &hub.deny(&request_id)?);

    let redirect = Envelope {
        protocol_version: PROTOCOL_VERSION,
        from: "main".to_owned(),
        to: None,
        message: RelayMessage::FieldRedirect {
            field: "clover".to_owned(),
            reason: "booster".to_owned(),
        },
    };
    print_replies("redirect from main", &hub.handle(redirect));

    let bad_command = Envelope {
        protocol_version: PROTOCOL_VERSION,
        from: "main".to_owned(),
        to: None,
        message: RelayMessage::Command {
            action: "shell".to_owned(),
        },
    };
    print_replies("disallowed command", &hub.handle(bad_command));

    let pause = Envelope {
        protocol_version: PROTOCOL_VERSION,
        from: "main".to_owned(),
        to: Some("alt1".to_owned()),
        message: RelayMessage::Command {
            action: "pause".to_owned(),
        },
    };
    print_replies("pause alt1", &hub.handle(pause));

    println!("members: {}", hub.members().len());
    Ok(())
}

fn run_dashboard_path() -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/dashboard/index.html");
    let resolved = path.canonicalize().unwrap_or(path);
    println!("{}", resolved.display());
    if !resolved.exists() {
        bail!("dashboard preview not found at {}", resolved.display());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Wave 3 commands
// ---------------------------------------------------------------------------

fn run_lua_check(path: &Path, json_output: bool) -> Result<()> {
    let source = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read Lua pattern {}", path.display()))?;
    let compiled = LuaSandbox::check_pattern(&source).and_then(|_metadata| {
        LuaSandbox::compile_and_expand(
            &source,
            &LuaPatternContext::default(),
            LuaBudget::default(),
        )
    });
    match compiled {
        Ok((metadata, steps)) => {
            if json_output {
                let output = json!({
                    "path": path.display().to_string(),
                    "valid": true,
                    "name": &metadata.name,
                    "length": metadata.length,
                    "width": metadata.width,
                    "repetitions": metadata.repetitions,
                    "alignment": metadata.alignment,
                    "settings": metadata.settings.clone().unwrap_or(Value::Null),
                    "expanded_steps": steps.len(),
                });
                println!("{}", serde_json::to_string_pretty(&output)?);
            } else {
                let settings_text = metadata
                    .settings
                    .as_ref()
                    .map(Value::to_string)
                    .unwrap_or_else(|| "-".to_owned());
                println!("lua pattern: {}", path.display());
                println!("valid: true");
                println!("name: {}", metadata.name);
                println!(
                    "dimensions: length={} width={} repetitions={} alignment={}",
                    metadata.length, metadata.width, metadata.repetitions, metadata.alignment
                );
                println!("settings: {settings_text}");
                println!("expanded_steps: {}", steps.len());
            }
            Ok(())
        }
        Err(error) => {
            if json_output {
                let output = json!({
                    "path": path.display().to_string(),
                    "valid": false,
                    "error": error.to_string(),
                });
                println!("{}", serde_json::to_string_pretty(&output)?);
            }
            bail!("Lua pattern rejected ({}): {error}", path.display());
        }
    }
}

fn run_calibrate(mock: bool, json_output: bool) -> Result<()> {
    let (windows, source) = if mock {
        (
            MockWindowLocator::with_sample_window()
                .find_game_windows()
                .context("mock window locator failed")?,
            "mock",
        )
    } else {
        #[cfg(windows)]
        {
            (
                nectarpilot_platform::WindowsWindowLocator::new()
                    .find_game_windows()
                    .context("failed to enumerate game windows")?,
                "windows",
            )
        }
        #[cfg(not(windows))]
        {
            (
                MockWindowLocator::empty()
                    .find_game_windows()
                    .context("mock window locator failed")?,
                "mock-fallback (native window discovery is Windows-only)",
            )
        }
    };
    let capture_modes: Vec<&'static str> = nectarpilot_platform::CaptureMode::Auto
        .fallback_chain()
        .iter()
        .map(|mode| mode.name())
        .collect();
    let recommended_yaml = recommended_calibration_yaml(&windows);

    if json_output {
        let windows_json: Vec<Value> = windows
            .iter()
            .map(|window| {
                json!({
                    "hwnd": format!("0x{:x}", window.hwnd),
                    "pid": window.pid,
                    "title": window.title,
                    "x": window.x,
                    "y": window.y,
                    "width": window.width,
                    "height": window.height,
                    "dpi_scale": window.dpi_scale,
                    "is_minimized": window.is_minimized,
                    "is_elevated": window.is_elevated,
                })
            })
            .collect();
        let output = json!({
            "source": source,
            "windows": windows_json,
            "window_count": windows.len(),
            "capture_modes": capture_modes,
            "recommended_yaml": recommended_yaml,
        });
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    println!(
        "Calibration scan (source={source}, windows={})",
        windows.len()
    );
    for (index, window) in windows.iter().enumerate() {
        println!(
            "  window[{index}]: title={:?} hwnd=0x{:x} pid={} pos=({},{}) size={}x{} dpi={:.2} minimized={} elevated={}",
            window.title,
            window.hwnd,
            window.pid,
            window.x,
            window.y,
            window.width,
            window.height,
            window.dpi_scale,
            window.is_minimized,
            window.is_elevated
        );
    }
    if windows.is_empty() {
        println!("  (no matching game windows detected)");
    }
    println!("CaptureMode fallback order: {}", capture_modes.join(" -> "));
    println!("Recommended calibration YAML:");
    print!("{recommended_yaml}");
    if !recommended_yaml.ends_with('\n') {
        println!();
    }
    Ok(())
}

fn recommended_calibration_yaml(windows: &[nectarpilot_platform::GameWindowInfo]) -> String {
    let mut yaml = String::from(concat!(
        "# NectarPilot recommended calibration (dry-run safe; review before merging)\n",
        "capture:\n",
        "  backend: auto\n",
        "  target_fps: 30\n",
        "  detection_fps: 10\n",
        "  dry_run: true\n",
        "  allow_window_capture_fallback: true\n",
        "vision:\n",
        "  backend: color-blob\n",
        "  min_confidence: 0.55\n",
        "  max_detections_per_frame: 128\n",
        "  smoothing_frames: 2\n",
        "  model_dir: models\n",
        "graphics:\n",
        "  preferred_capture_mode: auto\n",
        "  detection_frame_rate: 10\n",
        "  roblox_fps: 60\n",
        "  virtual_monitor_resolution: 1920x1080\n",
        "  ui_suspension_disabled: false\n",
        "  disable_cursor_return: false\n",
        "  memory_diagnostics_deep: false\n",
        "  linux_gpu: auto\n",
    ));
    if let Some(primary) = windows.first() {
        let title = primary.title.replace(['\r', '\n'], " ");
        yaml.push_str(&format!(
            "# primary_window: title={title:?} hwnd=0x{:x} pid={} size={}x{} pos=({},{}) dpi={:.2}\n",
            primary.hwnd,
            primary.pid,
            primary.width,
            primary.height,
            primary.x,
            primary.y,
            primary.dpi_scale
        ));
    } else {
        yaml.push_str("# primary_window: none detected (using synthetic/demo capture)\n");
    }
    yaml
}

fn run_capture(options: CaptureOptions) -> Result<()> {
    if options.native && options.dry_run {
        bail!("--native and --dry-run cannot be combined");
    }
    let effective_dry_run = !options.native;
    let (frame, source) = if options.native {
        capture_native_frame()?
    } else {
        let mut capture = StaticCapture::demo();
        let frame = capture
            .capture()
            .context("synthetic demo capture failed")?;
        (frame, capture.name().to_owned())
    };

    let detector = ColorBlobDetector::new(ColorBlobDetector::demo_classes());
    let detections = detector.detect(&frame);
    let ocr = GlyphOcrEngine::new();
    let ocr_regions = ocr
        .read_text(&frame, None)
        .context("glyph OCR probe on captured frame failed")?;
    let probe_input = "NECTAR 42";
    let probe_frame = synthetic_text_frame(probe_input);
    let probe_regions = ocr
        .read_text(&probe_frame, None)
        .context("glyph OCR self-test failed")?;
    let probe_text = probe_regions
        .iter()
        .map(|region| region.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");

    if let Some(out) = &options.out {
        let ppm = encode_ppm(&frame);
        write_file_creating_parents(out, &ppm)?;
    }

    if options.json {
        let detections_json: Vec<Value> = detections
            .iter()
            .map(|detection| {
                json!({
                    "class_id": &detection.class_id,
                    "label": &detection.label,
                    "confidence": detection.confidence,
                    "x": detection.centroid.x,
                    "y": detection.centroid.y,
                })
            })
            .collect();
        let ocr_json: Vec<Value> = ocr_regions
            .iter()
            .map(|region| json!({"text": &region.text, "confidence": region.confidence}))
            .collect();
        let probe_json: Vec<Value> = probe_regions
            .iter()
            .map(|region| json!({"text": &region.text, "confidence": region.confidence}))
            .collect();
        let output = json!({
            "source": source,
            "dry_run": effective_dry_run,
            "width": frame.width(),
            "height": frame.height(),
            "detections": detections.len(),
            "detection_items": detections_json,
            "ocr_engine": "glyph-5x7",
            "ocr_regions": ocr_regions.len(),
            "ocr_text": ocr_json,
            "ocr_probe": {
                "input": probe_input,
                "recognized": probe_text,
                "regions": probe_regions.len(),
                "items": probe_json,
            },
            "saved_ppm": options.out.as_ref().map(|path| path.display().to_string()),
        });
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    println!(
        "Capture complete: source={source} dry_run={effective_dry_run} size={}x{}",
        frame.width(),
        frame.height()
    );
    println!("Detections: {}", detections.len());
    for detection in &detections {
        println!(
            "  - {} confidence={:.2} centroid=({:.1},{:.1})",
            detection.class_id, detection.confidence, detection.centroid.x, detection.centroid.y
        );
    }
    println!(
        "OCR (glyph-5x7) on captured frame: {} region(s)",
        ocr_regions.len()
    );
    for region in &ocr_regions {
        println!("  - {:?} confidence={:.2}", region.text, region.confidence);
    }
    println!(
        "OCR probe {probe_input:?} -> {probe_text:?} ({} region(s))",
        probe_regions.len()
    );
    if let Some(out) = &options.out {
        println!(
            "Saved local PPM frame: {} (no uploads performed)",
            out.display()
        );
    }
    Ok(())
}

#[cfg(windows)]
fn capture_native_frame() -> Result<(RgbFrame, String)> {
    use nectarpilot_platform::{CaptureMode, WindowsCaptureBackend};
    let mut backend = WindowsCaptureBackend::from_primary_window(CaptureMode::Auto)
        .context("failed to locate a Roblox window for --native capture")?;
    let frame = backend.capture().context("native Windows capture failed")?;
    Ok((frame, "windows-native".to_owned()))
}

#[cfg(not(windows))]
fn capture_native_frame() -> Result<(RgbFrame, String)> {
    bail!("--native capture is only available on Windows builds; omit --native for synthetic capture")
}

fn encode_ppm(frame: &RgbFrame) -> Vec<u8> {
    let header = format!("P6\n{} {}\n255\n", frame.width(), frame.height());
    let mut bytes = Vec::with_capacity(header.len() + frame.as_rgb().len());
    bytes.extend_from_slice(header.as_bytes());
    bytes.extend_from_slice(frame.as_rgb());
    bytes
}

fn build_dry_run_engine(config: AppConfig) -> AutomationEngine {
    AutomationEngine::with_default_store(
        Box::new(StaticCapture::demo()),
        Box::new(DryRunInput::new(100_000)),
        Box::new(ColorBlobDetector::new(ColorBlobDetector::demo_classes())),
        None,
        config,
    )
}

#[cfg(windows)]
fn build_live_engine(config: AppConfig) -> Result<AutomationEngine> {
    use nectarpilot_platform::{
        CaptureMode, LiveInputUnlock, WindowsCaptureBackend, WindowsInputBackend,
    };
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    let locator = nectarpilot_platform::WindowsWindowLocator::new();
    let windows = locator
        .find_game_windows()
        .context("failed to locate a Roblox window for --live run")?;
    let primary = windows
        .first()
        .ok_or_else(|| anyhow!("no visible Roblox window found; refusing --live run"))?;
    let mut input = WindowsInputBackend::new(
        LiveInputUnlock::acknowledge_live_input(),
        Arc::new(AtomicBool::new(false)),
        config.safety.max_actions_per_minute,
    );
    input.set_origin_offset(primary.x, primary.y);
    let shared_kill_switch = input.kill_switch_flag();
    let capture = WindowsCaptureBackend::new(primary.hwnd, CaptureMode::Auto);
    let detector = ColorBlobDetector::new(ColorBlobDetector::demo_classes());
    let mut engine = AutomationEngine::with_default_store(
        Box::new(capture),
        Box::new(input),
        Box::new(detector),
        None,
        config,
    );
    engine.context_mut().kill_switch = shared_kill_switch;
    Ok(engine)
}

fn run_engine(options: RunOptions) -> Result<()> {
    if options.live && options.dry_run {
        bail!("--live and --dry-run cannot be combined");
    }
    if options.live && !options.acknowledge_risk {
        bail!(
            "--live requires --acknowledge-risk: live OS input injection is refused without an explicit risk acknowledgement"
        );
    }
    let effective_dry_run = !options.live;
    let mut config = load_effective_config(&options.config_path)?;
    config.capture.dry_run = effective_dry_run;
    config.safety.dry_run_default = effective_dry_run;
    let tick_ms = config.gather.movement_tick_ms;

    let mut engine = if options.live {
        #[cfg(windows)]
        {
            build_live_engine(config)?
        }
        #[cfg(not(windows))]
        {
            bail!(
                "--live --acknowledge-risk requires native Windows capture/input backends, which are unavailable on this platform"
            );
        }
    } else {
        build_dry_run_engine(config)
    };

    if let Some(profile_id) = &options.profile {
        let profile = builtin_profile(profile_id).ok_or_else(|| {
            anyhow!(
                "unknown built-in profile `{profile_id}`; available: blue, blue_eco, red, mixed, all_hives"
            )
        })?;
        engine
            .context_mut()
            .apply_profile(profile.clone())
            .map_err(|error| anyhow!("failed to apply profile: {error}"))?;
        engine
            .gather_mut()
            .adopt_profile(profile)
            .map_err(|error| anyhow!("failed to apply gather profile: {error}"))?;
    }
    engine.set_field(&options.field);
    engine.set_recording_enabled(true);

    let ticks = options.ticks.max(1);
    let summary = engine
        .run_ticks(ticks, Duration::from_millis(tick_ms.max(10)))
        .map_err(|error| anyhow!("automation engine run failed: {error}"))?;
    let recording = engine.context().recording.clone().unwrap_or_default();
    if let Some(record_path) = &options.record {
        write_file_creating_parents(record_path, recording.to_jsonl().as_bytes())?;
    }

    if options.json {
        let output = json!({
            "dry_run": effective_dry_run,
            "live": options.live,
            "ticks_requested": ticks,
            "ticks_run": summary.ticks_run,
            "final_state": summary.final_state.as_str(),
            "total_actions": summary.total_actions,
            "chosen_classes": &summary.chosen_classes,
            "recorded_ticks": recording.len(),
            "recording_path": options.record.as_ref().map(|path| path.display().to_string()),
            "field": &options.field,
        });
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    println!(
        "Run complete: dry_run={effective_dry_run} ticks={} final_state={} total_actions={} recorded_ticks={} field={}",
        summary.ticks_run,
        summary.final_state,
        summary.total_actions,
        recording.len(),
        options.field
    );
    if let Some(record_path) = &options.record {
        println!(
            "Gather recording saved: {} ({} tick(s), JSONL)",
            record_path.display(),
            recording.len()
        );
    }
    Ok(())
}

fn run_serve(config_path: &Path, options: ServeOptions) -> Result<()> {
    let ip = parse_loopback_only("--bind", &options.bind)?;
    validate_port("--port", options.port)?;
    validate_port("--mcp-port", options.mcp_port)?;
    let config = load_effective_config(config_path)?;
    let url = format_http_url(ip, options.port);
    let mcp_enabled = options.mcp || env_flag("NECTARPILOT_MCP");

    println!("NectarPilot loopback IPC server plan");
    println!("  bind: {ip} (loopback-only validated)");
    println!("  url: {url}");
    println!("  config: {} — {}", config_path.display(), config.summary());
    if mcp_enabled {
        println!(
            "  mcp: enabled (opt-in) at {}/mcp",
            format_http_url(ip, options.mcp_port)
        );
    } else {
        println!("  mcp: disabled (pass --mcp or set NECTARPILOT_MCP=1 to enable)");
    }
    println!("  mcp_port: {}", options.mcp_port);

    if options.check {
        println!("  check: OK (loopback bind validated; server not started)");
        return Ok(());
    }

    // Loopback IPC server host wired to nectarpilot-ipc (Gate 3).
    let ui_dist = {
        let relative = PathBuf::from("ui/dist");
        if relative.exists() {
            Some(relative)
        } else {
            let from_manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/dist");
            from_manifest.exists().then_some(from_manifest)
        }
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("failed to start async runtime for IPC server")?;
    runtime.block_on(async move {
        let state = nectarpilot_ipc::new_app_state(config);
        let ipc_handle = nectarpilot_ipc::start_ipc_server(
            nectarpilot_ipc::IpcServerConfig {
                bind_addr: ip,
                port: options.port,
                token: None,
                ui_dist_dir: ui_dist,
                allow_ui_fallback: true,
            },
            state.clone(),
        )
        .await
        .context("failed to start loopback IPC server")?;

        println!("NectarPilot IPC server listening");
        println!("  url: {}", ipc_handle.url);
        println!("  ws:  {}", ipc_handle.ws_url("/ws/state"));
        println!("  bearer_token: {}", ipc_handle.token);

        let mcp_handle = if mcp_enabled {
            let mcp_cfg = nectarpilot_ipc::mcp_config_from_env().unwrap_or(
                nectarpilot_ipc::McpServerConfig {
                    bind_addr: ip,
                    port: options.mcp_port,
                    token: nectarpilot_ipc::generate_session_token(),
                },
            );
            let handle = nectarpilot_ipc::start_mcp_server(mcp_cfg, state)
                .await
                .context("failed to start opt-in MCP server")?;
            println!("  mcp_url: {}", handle.url);
            println!("  mcp_token: {}", handle.token);
            Some(handle)
        } else {
            None
        };

        println!("Press Ctrl+C to stop.");
        tokio::signal::ctrl_c()
            .await
            .context("failed while waiting for Ctrl+C")?;

        if let Some(handle) = mcp_handle {
            handle.shutdown();
        }
        ipc_handle.shutdown();
        Ok::<(), anyhow::Error>(())
    })
}

fn parse_join_policy(raw: &str) -> Result<JoinPolicy> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "open" => Ok(JoinPolicy::Open),
        "approval" => Ok(JoinPolicy::Approval),
        "trusted_only" | "trusted-only" | "trusted" => Ok(JoinPolicy::TrustedOnly),
        other => bail!("invalid --policy {other:?}; expected approval, open, or trusted_only"),
    }
}

fn join_policy_name(policy: JoinPolicy) -> &'static str {
    match policy {
        JoinPolicy::Open => "open",
        JoinPolicy::Approval => "approval",
        JoinPolicy::TrustedOnly => "trusted_only",
    }
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

fn run_relay_server(config_path: &Path, options: RelayServerOptions) -> Result<()> {
    let RelayServerOptions {
        bind,
        port,
        allow_lan,
        policy,
        self_hosted,
        psk,
        check,
    } = options;
    let ip = parse_relay_bind(&bind, allow_lan)?;
    validate_port("--port", port)?;
    let policy = parse_join_policy(&policy)?;
    let config = load_effective_config(config_path)?;
    let max_members = usize::from(config.relay.max_members).clamp(1, 64);
    let psk_provided = psk.is_some();
    let secret = match psk {
        Some(value) => {
            validate_psk(&value).map_err(|error| anyhow!("invalid --psk: {error}"))?;
            value
        }
        None => generate_host_token(),
    };
    let lan_label = if allow_lan && !ip.is_loopback() {
        "LAN allowed via --allow-lan"
    } else {
        "loopback-only"
    };

    if self_hosted {
        let mut relay_config = SelfHostedRelayConfig::loopback(secret.clone())
            .with_port(port)
            .with_allow_lan(allow_lan)
            .with_policy(policy)
            .with_max_members(max_members);
        relay_config.bind_addr = ip;
        relay_config
            .validate()
            .map_err(|error| anyhow!("invalid self-hosted relay configuration: {error}"))?;
        let url = format_http_url(ip, port);
        println!("Self-hosted relay server plan (HTTP/WS)");
        println!("  bind: {ip}:{port} ({lan_label})");
        println!("  url: {url}");
        println!("  ws: {url}/ws/relay");
        println!("  policy: {}", join_policy_name(policy));
        println!("  max_members: {max_members}");
        println!(
            "  psk: {}",
            if psk_provided {
                "provided and validated"
            } else {
                "generated host token"
            }
        );
        if check {
            println!("  check: OK (bind, policy, and PSK validated; server not started)");
            return Ok(());
        }
        if !psk_provided {
            println!("  host_token: {secret}");
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .context("failed to create Tokio runtime")?;
        runtime.block_on(async move {
            let server = SelfHostedRelayServer::bind(relay_config)
                .await
                .map_err(|error| anyhow!("failed to bind self-hosted relay: {error}"))?;
            println!(
                "Self-hosted relay listening on http://{} (Ctrl-C to stop)",
                server.local_addr()
            );
            server
                .serve_with_shutdown(shutdown_signal())
                .await
                .map_err(|error| anyhow!("self-hosted relay stopped with error: {error}"))
        })?;
        return Ok(());
    }

    let mut bind_config = LocalRelayBindConfig::loopback(secret.clone())
        .with_port(port)
        .with_allow_lan(allow_lan)
        .with_policy(policy)
        .with_max_members(max_members);
    bind_config.bind_addr = ip;
    bind_config
        .validate()
        .map_err(|error| anyhow!("invalid local relay configuration: {error}"))?;
    println!("Local relay server plan (AEAD-encrypted TCP)");
    println!("  bind: {ip}:{port} ({lan_label})");
    println!("  policy: {}", join_policy_name(policy));
    println!("  max_members: {max_members}");
    println!(
        "  psk: {}",
        if psk_provided {
            "provided and validated"
        } else {
            "generated pairing code"
        }
    );
    if check {
        println!("  check: OK (bind, policy, and PSK validated; server not started)");
        return Ok(());
    }
    if !psk_provided {
        println!("  pairing_code: {secret}");
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("failed to create Tokio runtime")?;
    runtime.block_on(async move {
        let server = LocalRelayServer::bind(bind_config)
            .await
            .map_err(|error| anyhow!("failed to bind local relay: {error}"))?;
        println!(
            "Local relay listening on {} (AEAD ChaCha20-Poly1305, Ctrl-C to stop)",
            server.local_addr()
        );
        server
            .serve_with_shutdown(shutdown_signal())
            .await
            .map_err(|error| anyhow!("local relay stopped with error: {error}"))
    })?;
    Ok(())
}

fn run_replay(recording_path: &Path, max_ticks: Option<u32>, json_output: bool) -> Result<()> {
    let recording = GatherRecording::load_jsonl_file(recording_path)
        .with_context(|| format!("failed to load gather recording {}", recording_path.display()))?;
    let total = recording.len();
    let limit = max_ticks
        .map(|count| count as usize)
        .unwrap_or(total)
        .min(total);
    let ticks = &recording.ticks()[..limit];

    if json_output {
        let output = json!({
            "path": recording_path.display().to_string(),
            "total_ticks": total,
            "replayed_ticks": ticks.len(),
            "ticks": ticks,
        });
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    println!(
        "Replay: {} (ticks={}/{})",
        recording_path.display(),
        ticks.len(),
        total
    );
    for tick in ticks {
        let pick = tick
            .chosen_index
            .map(|index| index.to_string())
            .unwrap_or_else(|| "none".to_owned());
        let score = tick
            .chosen_score
            .map(|score| format!("{score:.3}"))
            .unwrap_or_else(|| "-".to_owned());
        println!(
            "  tick {}: field={} detections={} pick={} score={} reason={:?} action={}",
            tick.tick,
            tick.field,
            tick.detections.len(),
            pick,
            score,
            tick.reason,
            tick.action
        );
    }
    Ok(())
}

fn run_export_preset(
    config_path: &Path,
    name: &str,
    out: &Path,
    fallback_default: bool,
) -> Result<()> {
    nectarpilot_core::presets::validate_preset_name(name)
        .map_err(|error| anyhow!("invalid preset name: {error}"))?;
    let config = load_effective_config(config_path)?;
    let preset = match config.presets.get(name) {
        Some(preset) => preset.clone(),
        None if fallback_default => PresetConfig::default(),
        None => bail!(
            "preset {name:?} not found in {} (pass --fallback-default to export a default preset)",
            config_path.display()
        ),
    };
    let yaml = export_sanitized_preset(&preset)
        .map_err(|error| anyhow!("failed to export preset: {error}"))?;
    let yaml = redact_string_secrets(&yaml);
    write_file_creating_parents(out, yaml.as_bytes())?;
    println!(
        "exported preset {name:?} to {} (secrets redacted, local-only)",
        out.display()
    );
    Ok(())
}

fn run_diagnostics(config_path: &Path, out: &Path) -> Result<()> {
    let config = load_effective_config(config_path)?;
    let generated_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

    let mut config_value =
        serde_json::to_value(&config).context("failed to serialize config for diagnostics")?;
    redact_secrets(&mut config_value);
    let mut redacted_yaml = serde_yaml::to_string(&config_value)
        .context("failed to serialize redacted config YAML")?;
    redacted_yaml = redact_string_secrets(&redacted_yaml);
    if !redacted_yaml.ends_with('\n') {
        redacted_yaml.push('\n');
    }

    let backends_json: Vec<Value> = backend_statuses()
        .iter()
        .map(|backend| {
            json!({
                "name": backend.name,
                "state": backend.state,
                "notes": backend.notes,
            })
        })
        .collect();
    let system = json!({
        "generated_at": &generated_at,
        "name": "nectarpilot",
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "platform_backends": backends_json,
        "vision": {
            "detector": &config.vision.backend,
            "detector_demo_classes": ColorBlobDetector::demo_classes().len(),
            "ocr": "glyph-5x7",
            "ocr_available": true,
            "onnx_models": model_registry_status(&config),
            "demo_frame": {
                "width": DEMO_WIDTH,
                "height": DEMO_HEIGHT,
            },
        },
        "token_classes": default_token_registry().len(),
        "builtin_profiles": builtin_profiles().len(),
        "builtin_lua_patterns": builtin_lua_patterns().len(),
        "safety": {
            "dry_run": config.capture.dry_run,
            "dry_run_default": config.safety.dry_run_default,
            "relay_loopback_only": !config.relay.allow_lan,
            "remote_enabled": config.remote.enabled,
            "telemetry_enabled": config.telemetry.enabled,
        },
        "network_uploads": "none (local-only bundle)",
    });
    let files = ["config_redacted.yaml", "system.json", "manifest.json"];
    let manifest = json!({
        "generated_at": &generated_at,
        "redaction_applied": true,
        "uploaded": false,
        "files": files,
    });

    std::fs::create_dir_all(out)
        .with_context(|| format!("failed to create diagnostics directory {}", out.display()))?;
    let system_text = format!("{}\n", serde_json::to_string_pretty(&system)?);
    let manifest_text = format!("{}\n", serde_json::to_string_pretty(&manifest)?);
    write_file_creating_parents(&out.join("config_redacted.yaml"), redacted_yaml.as_bytes())?;
    write_file_creating_parents(&out.join("system.json"), system_text.as_bytes())?;
    write_file_creating_parents(&out.join("manifest.json"), manifest_text.as_bytes())?;

    println!("Diagnostic bundle written to {}", out.display());
    println!("  files: {}", files.join(", "));
    println!("  redaction_applied=true");
    println!("NO data was uploaded. Secrets were redacted locally.");
    Ok(())
}
