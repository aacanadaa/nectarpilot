use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use nectarpilot_core::config::PlanterConfig;
use nectarpilot_core::{
    ActiveBuff, AppConfig, GatherState, HiveColor, MovementProfile, PlanterPlanner, Point,
    PriorityScorer,
};
use nectarpilot_platform::{backend_statuses, DryRunInput, InputBackend};
use nectarpilot_relay::{
    Envelope, JoinPolicy, LocalRelayHub, RelayMessage, Role, PROTOCOL_VERSION,
};
use nectarpilot_script::PatternPlan;
use nectarpilot_vision::{demo_scene, ColorBlobDetector, Detector, DEMO_HEIGHT, DEMO_WIDTH};
use std::path::{Path, PathBuf};

#[derive(Debug, Parser)]
#[command(
    name = "nectarpilot",
    version,
    about = "NectarPilot — local-first, open-source, clean-room macro scaffold (M0)"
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
    /// Print build, safety-default, and backend status information.
    Doctor,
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
    /// Print a sample planter schedule.
    Plan {
        #[arg(long, default_value_t = 240)]
        horizon_minutes: u32,
    },
    /// Exercise the in-memory relay policy engine (no sockets are opened).
    RelayDemo,
    /// Print the path to the static local dashboard preview.
    DashboardPath,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Doctor => run_doctor(),
        Commands::ValidateConfig { path } => {
            let path = path.unwrap_or(cli.config);
            run_validate_config(&path)
        }
        Commands::ConfigInit { path, force } => {
            let path = path.unwrap_or(cli.config);
            run_config_init(&path, force)
        }
        Commands::ValidatePattern { path } => run_validate_pattern(&path),
        Commands::Simulate { ticks } => run_simulate(ticks),
        Commands::Plan { horizon_minutes } => run_plan(horizon_minutes),
        Commands::RelayDemo => run_relay_demo(),
        Commands::DashboardPath => run_dashboard_path(),
    }
}

fn run_doctor() -> Result<()> {
    println!("NectarPilot {}", env!("CARGO_PKG_VERSION"));
    println!(
        "Mode: clean-room M0 scaffold — no game capture, no native input injection, no network"
    );
    let config = AppConfig::default();
    config
        .validate()
        .context("built-in default config invalid")?;
    println!("Built-in default config: OK");
    println!("  {}", config.summary());
    println!("Platform backends:");
    for backend in backend_statuses() {
        println!(
            "  {:<8} {:<11} {}",
            backend.name, backend.state, backend.notes
        );
    }
    println!("Safety defaults: dry_run={}, relay_loopback_only={}, remote_enabled={}, telemetry_enabled={}",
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

fn run_plan(horizon_minutes: u32) -> Result<()> {
    let config = PlanterConfig {
        enabled: true,
        max_planters: 2,
        horizon_minutes: horizon_minutes.clamp(5, 1440),
        tracks: PlanterPlanner::sample_tracks(),
    };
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
