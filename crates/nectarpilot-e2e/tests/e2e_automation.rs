//! Full synthetic end-to-end automation suite.
//!
//! Exercises the real crate pipeline together:
//! `core` -> `vision` -> `platform` -> `script` -> `engine` -> `relay` -> `ipc`.

use std::collections::BTreeMap;
use std::time::Duration;

use nectarpilot_core::{
    blue_profile, builtin_profile, builtin_profiles, default_state_roots, profile_content_hash,
    save_profile_json, AppConfig, LootScheduleCombo, NectarTarget, NectarType, PathStoreHandle,
    PlanterKind, PlanterRuntimeState, PlanterSolver, PlanterStudioConfig,
};
use nectarpilot_e2e::{
    http_request, rpc_ok, temp_dir, ws_connect, ws_next_event, ws_next_json, SharedDryRunInput,
};
use nectarpilot_engine::boosts::{
    AutoBoostAction, AutoFieldBoostConfig, AutoFieldBoostController, AutoJellyAction,
    AutoJellyConfig, AutoJellyController, BoostInventory, HotbarAction, HotbarScheduler,
    JellyRollObservation, JellyStopReason,
};
use nectarpilot_engine::collect::{
    BossKind, CollectAction, CollectConfig, CollectScheduler, DispenserKind,
};
use nectarpilot_engine::hops::{
    JoinVerification, MondoHopAction, MondoHopConfig, MondoHopController,
    ServerHopConfig, ServerHopController, ServerHopDecision, ServerHopFailure,
    ServerHopStopReason, VicHopAction, VicHopConfig, VicHopController, VicHopError,
    VicHopPhase, VicTimeoutKind,
};
use nectarpilot_engine::inventory::{
    InventoryScannerConfig, InventoryScannerState, RawItemCount, ScrollToTopOutcome,
};
use nectarpilot_engine::memory_match::{
    MemoryMatchMove, MemoryMatchSolver, MemoryMatchTier, SecondPickOutcome,
};
use nectarpilot_engine::quests::{
    BearGiver, QuestAction, QuestController, QuestSettings, QuestWorkKind, ScrollCalibration,
};
use nectarpilot_engine::rbc::{
    FieldNavigationMode, RbcAction, RbcConfig, RbcController, RbcRole,
};
use nectarpilot_engine::reporting::{
    NectarSnapshot, ReportPreview, ReportTheme, SessionTracker, WebhookConfig,
};
use nectarpilot_engine::tad_sync::{
    GlitterAction, TadAltAction, TadSyncBroadcast, TadSyncConfig, TadSyncController,
    TadSyncDecision, TadSyncRole,
};
use nectarpilot_engine::{
    AutomationEngine, EngineContext, EngineEvent, EngineState, FieldRouter, GatherController,
    GatherDecision, PlanterExecuted, PlanterExecutionAction, PlanterExecutor,
};
use nectarpilot_ipc::{new_app_state, start_ipc_server, IpcServerConfig};
use nectarpilot_platform::{CaptureBackend, StaticCapture};
use nectarpilot_script::{
    builtin_lua_patterns, GatherRecording, LuaBudget, LuaPatternContext, LuaSandbox, PathTestCase,
    PathTestSuite,
};
use nectarpilot_vision::{
    rgb_to_hsv, synthetic_multi_token_scene, synthetic_text_frame, CalibratedCvDetector,
    ColorBlobDetector, Detector, GlyphOcrEngine, HsvColorClass, HsvRange, OcrEngine,
    MULTI_TOKEN_COLORS,
};
use serde_json::json;

const T0: i64 = 5_000_000;

fn demo_detections() -> Vec<nectarpilot_core::Detection> {
    let detector = ColorBlobDetector::new(ColorBlobDetector::demo_classes());
    detector.detect(&nectarpilot_vision::demo_scene(0))
}

fn calibrated_detector() -> CalibratedCvDetector {
    let classes: Vec<HsvColorClass> = MULTI_TOKEN_COLORS
        .iter()
        .enumerate()
        .map(|(index, color)| {
            let hsv = rgb_to_hsv(*color);
            HsvColorClass::new(
                format!("token_{index}"),
                format!("Token {index}"),
                nectarpilot_core::TokenKind::Special,
                vec![HsvRange::new(
                    (hsv[0] - 12.0).rem_euclid(360.0),
                    (hsv[0] + 12.0).rem_euclid(360.0),
                    0.45,
                    1.0,
                    0.3,
                    1.0,
                )],
            )
            .with_min_area(30)
        })
        .collect();
    CalibratedCvDetector::new(classes)
}

fn studio_config() -> PlanterStudioConfig {
    PlanterStudioConfig {
        max_planters: 2,
        max_slots_per_nectar_early: 2,
        harvest_min_hours: 1.0,
        harvest_after_hours: 2.0,
        harvest_fully_grown: true,
        harvest_automatically: true,
        nectar_targets: vec![
            NectarTarget::new(NectarType::Comforting, 100.0).with_priority(2),
            NectarTarget::new(NectarType::Motivating, 100.0).with_priority(2),
        ],
        loot_schedules: vec![
            LootScheduleCombo {
                id: "clover_candy".to_owned(),
                planter: PlanterKind::Candy,
                field: "clover".to_owned(),
                duration_minutes: 90.0,
                expected_nectar: 18.0,
                points: LootScheduleCombo::default_points(),
            },
            LootScheduleCombo {
                id: "pine_hydro".to_owned(),
                planter: PlanterKind::Hydroponic,
                field: "pine_tree".to_owned(),
                duration_minutes: 120.0,
                expected_nectar: 24.0,
                points: LootScheduleCombo::default_points(),
            },
        ],
        search_missing_planters: true,
        screenshots_on_miss: false,
        ..PlanterStudioConfig::default()
    }
}

#[test]
fn full_synthetic_gather_cycle_records_and_replays_jsonl() {
    // Vision layer: color blobs, calibrated HSV detector, and glyph OCR.
    let demo_frame = StaticCapture::demo().capture().expect("demo frame");
    let blobs = ColorBlobDetector::new(ColorBlobDetector::demo_classes()).detect(&demo_frame);
    assert!(blobs.len() >= 4);

    let calibrated = calibrated_detector();
    let calibrated_hits = calibrated.detect(&synthetic_multi_token_scene(3));
    assert_eq!(calibrated_hits.len(), 6);

    let ocr = GlyphOcrEngine::new();
    let regions = ocr
        .read_text(&synthetic_text_frame("QUEST 42"), None)
        .expect("glyph OCR");
    assert!(regions
        .iter()
        .any(|region| region.text.contains("QUEST")));

    // Engine layer: 12+ ticks in dry-run with recording enabled.
    let config = AppConfig::default();
    assert!(config.capture.dry_run && config.safety.dry_run_default);
    let store = PathStoreHandle::new(default_state_roots(&config));
    let input = SharedDryRunInput::new(5_000);
    let mut engine = AutomationEngine::new(
        Box::new(StaticCapture::demo()),
        Box::new(input.clone()),
        Box::new(ColorBlobDetector::new(ColorBlobDetector::demo_classes())),
        None,
        config.clone(),
        store.clone(),
    );
    engine.start().expect("engine starts");
    engine.set_recording_enabled(true);
    let summary = engine
        .run_ticks(12, Duration::from_millis(100))
        .expect("12 ticks");
    assert_eq!(summary.ticks_run, 12);
    assert_eq!(summary.final_state, EngineState::Gathering);
    assert_eq!(summary.chosen_classes.len(), 12);
    assert!(summary.total_actions >= 12);
    assert!(input.actions().iter().any(|action| matches!(
        action,
        nectarpilot_platform::InputAction::MoveTo { .. }
    )));

    // Recording: JSONL round trip + deterministic step replay.
    let recording = engine
        .context()
        .recording
        .as_ref()
        .expect("recording enabled")
        .clone();
    assert_eq!(recording.len(), 12);
    let dir = temp_dir("gather-recording");
    let path = dir.join("gather.jsonl");
    recording.save_jsonl(&path).expect("save recording");
    let reloaded = GatherRecording::load_jsonl_file(&path).expect("load recording");
    assert_eq!(reloaded, recording);
    for index in 0..reloaded.len() {
        let tick = reloaded.step(index).expect("tick by index");
        assert_eq!(tick.tick as usize, index + 1);
        assert_eq!(tick.action, "move_to_token");
        assert!(tick.chosen_index.is_some());
        assert!(tick.detections.len() >= 4);
    }
    assert!(reloaded.step(reloaded.len()).is_none());
    assert!(reloaded.to_jsonl().lines().count() == 12);

    // Reactive store sync and engine snapshot.
    assert_eq!(store.get_path("state.tick"), Some(json!(12)));
    assert_eq!(store.get_path("state.status"), Some(json!("gathering")));
    assert_eq!(store.get_path("state.dry_run"), Some(json!(true)));
    let snapshot = engine.snapshot();
    assert_eq!(snapshot.recording_ticks, 12);
    assert!(!snapshot.kill_switch);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_gather_profiles_reload_empty_patrol_and_lua_fallback() {
    // All five built-in profiles exist, validate, and pick demo targets.
    let ids = ["blue", "blue_eco", "red", "mixed", "all_hives"];
    assert_eq!(builtin_profiles().len(), 5);
    let mut token_pickers = 0;
    for id in ids {
        let profile = builtin_profile(id).unwrap_or_else(|| panic!("missing {id}"));
        assert!(!profile.name.is_empty());
        let mut controller = GatherController::new(profile);
        controller.set_field("sunflower");
        let mut ctx = EngineContext::from_config(AppConfig::default());
        let decision = controller.tick(&demo_detections(), true, &mut ctx, 0);
        match decision {
            GatherDecision::MoveToToken { score, .. } => {
                assert!(score.final_score > 0.0);
                token_pickers += 1;
            }
            GatherDecision::IdleSquarePatrol { .. } => {}
            other => panic!("{id}: unexpected decision {other:?}"),
        }
        assert_eq!(controller.tick_count(), 1);
    }
    assert!(
        token_pickers >= 3,
        "expected most built-in profiles to pick demo tokens, got {token_pickers}"
    );

    // Live profile reload from disk updates the hash and emits an event.
    let dir = temp_dir("profile-reload");
    let path = dir.join("custom_blue.json");
    let mut custom = blue_profile();
    custom.name = "Blue Live Reload".to_owned();
    custom.tuning.idle_square_walk_edge_studs = 30.0;
    save_profile_json(&path, &custom).expect("save profile");
    let before_hash = profile_content_hash(&blue_profile());
    let after_hash = profile_content_hash(&custom);
    assert_ne!(before_hash, after_hash);

    let mut controller = GatherController::new(blue_profile());
    let old_hash = controller.profile_hash().to_owned();
    let reloaded_hash = controller.reload_profile_path(&path).expect("reload");
    assert_ne!(old_hash, reloaded_hash);
    assert_eq!(controller.profile().name, "Blue Live Reload");
    let events = controller.drain_events();
    assert!(events.iter().any(|event| matches!(
        event,
        EngineEvent::ProfileReloaded { name, hash }
            if name == "Blue Live Reload" && *hash == reloaded_hash
    )));
    assert!(controller.reload_profile_path(&dir.join("missing.yaml")).is_err());

    // Engine-level live profile reload.
    let store = PathStoreHandle::fresh();
    let input = SharedDryRunInput::new(1_000);
    let mut engine = AutomationEngine::new(
        Box::new(StaticCapture::demo()),
        Box::new(input),
        Box::new(ColorBlobDetector::new(ColorBlobDetector::demo_classes())),
        None,
        AppConfig::default(),
        store,
    );
    let engine_old_hash = engine.context().active_profile_hash.clone();
    let engine_new_hash = engine.reload_profile(&path).expect("engine reload");
    assert_ne!(engine_old_hash, engine_new_hash);
    assert_eq!(engine.gather().profile_hash(), engine_new_hash);

    // Empty detections -> idle-square patrol with uninterruptible laps.
    let mut profile = blue_profile();
    profile.tuning.idle_square_walk_edge_studs = 24.0;
    profile.tuning.idle_square_uninterruptible_every_n_laps = 2;
    let mut patrol = GatherController::new(profile);
    let mut ctx = EngineContext::from_config(AppConfig::default());
    for (index, expected_step) in [0u32, 1, 2, 3].into_iter().enumerate() {
        let decision = patrol.tick(&[], true, &mut ctx, index as u64 * 1_000);
        match decision {
            GatherDecision::IdleSquarePatrol { step, edge_studs } => {
                assert_eq!(step, expected_step);
                assert_eq!(edge_studs, 24.0);
            }
            other => panic!("expected IdleSquarePatrol, got {other:?}"),
        }
    }
    assert_eq!(patrol.idle_laps_completed(), 1);
    let start_lap_two = patrol.tick(&[], true, &mut ctx, 4_000);
    assert!(matches!(
        start_lap_two,
        GatherDecision::IdleSquarePatrol { step: 0, .. }
    ));
    assert!(patrol.idle_lap_uninterruptible());

    // Vision unavailable -> automatic Lua pattern fallback through LuaSandbox.
    let fallback_input = SharedDryRunInput::new(5_000);
    let mut engine = AutomationEngine::new(
        Box::new(StaticCapture::demo()),
        Box::new(fallback_input.clone()),
        Box::new(ColorBlobDetector::new(ColorBlobDetector::demo_classes())),
        None,
        AppConfig::default(),
        PathStoreHandle::fresh(),
    );
    engine.set_field("pine_tree");
    engine.set_vision_available(false);
    engine.start().unwrap();
    let outcome = engine.step_tick(0, Duration::from_millis(100)).unwrap();
    assert!(!outcome.vision_available);
    assert!(matches!(
        outcome.decision,
        Some(GatherDecision::FallbackToPattern { .. })
    ));
    assert!(!fallback_input.is_empty());
    assert!(engine.context().events.iter().any(|event| matches!(
        event,
        EngineEvent::PatternFallback { field, .. } if field == "pine_tree"
    )));

    // Built-in `.lua` source executes through the sandbox into real steps.
    let pine = builtin_lua_patterns()
        .into_iter()
        .find(|entry| entry.id == "pine_tree")
        .expect("pine_tree builtin");
    let (metadata, steps) = LuaSandbox::compile_and_expand(
        &pine.source,
        &LuaPatternContext::default(),
        LuaBudget::default(),
    )
    .expect("pine_tree expands");
    assert!(!metadata.name.is_empty());
    assert!(!steps.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn field_router_routes_hive_cannon_and_all_fields() {
    let router = FieldRouter::new();
    assert_eq!(router.fields().len(), 17);
    assert_eq!(router.nodes().len(), 19);
    assert!(router.has_node("hive"));
    assert!(router.has_node("cannon"));

    for field in router.fields() {
        let route = router
            .route("hive", field)
            .unwrap_or_else(|error| panic!("hive->{field}: {error}"));
        assert!(!route.is_empty());
        assert_eq!(route.first().unwrap().from, "hive");
        assert_eq!(route.last().unwrap().to, *field);
        for pair in route.windows(2) {
            assert_eq!(pair[0].to, pair[1].from);
        }
        let steps = router.route_to_steps("hive", field).expect("route steps");
        assert!(!steps.is_empty());
        let back = router.route(field, "hive").expect("route back");
        assert_eq!(back.first().unwrap().from, *field);
        assert_eq!(back.last().unwrap().to, "hive");
    }

    let to_coconut = router.route("hive", "coconut").expect("coconut route");
    assert!(to_coconut
        .iter()
        .any(|segment| segment.method == nectarpilot_engine::TravelMethod::Cannon));
    assert_eq!(to_coconut.first().unwrap().to, "cannon");
    let to_sunflower = router.route("hive", "sunflower").expect("sunflower route");
    assert_eq!(to_sunflower.len(), 1);
    assert!(to_sunflower
        .iter()
        .all(|segment| segment.method == nectarpilot_engine::TravelMethod::Walk));

    // Aliases and unknown nodes.
    let aliased = router.route("Blue Flower", "pinetree").unwrap();
    assert_eq!(aliased.first().unwrap().from, "blue_flower");
    assert_eq!(aliased.last().unwrap().to, "pine_tree");
    assert!(router.route("hive", "atlantis").is_err());

    // Path test suite executes against the router.
    let suite = PathTestSuite {
        name: "router-e2e".to_owned(),
        description: "hive to cannon and fields".to_owned(),
        cases: vec![
            PathTestCase {
                name: "hive_to_coconut_via_cannon".to_owned(),
                from_field: "hive".to_owned(),
                to_field: "coconut".to_owned(),
                expected_direction: Some("Forward".to_owned()),
                expected_pattern: Some("cannon".to_owned()),
                ..PathTestCase::default()
            },
            PathTestCase {
                name: "hive_to_sunflower_walk".to_owned(),
                from_field: "hive".to_owned(),
                to_field: "sunflower".to_owned(),
                expected_direction: Some("Forward".to_owned()),
                expected_pattern: Some("walk".to_owned()),
                ..PathTestCase::default()
            },
        ],
    };
    suite.validate().expect("suite valid");
    let results = router.run_path_test_suite(&suite);
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|result| result.passed));
}

#[test]
fn planter_solver_and_executor_multi_nectar_cycle_and_reconcile() {
    let config = studio_config();

    // PlanterSolver produces a multi-nectar schedule with plant + harvest items.
    let schedule = PlanterSolver::solve(&config, &PlanterRuntimeState::default(), 180)
        .expect("planter schedule");
    assert_eq!(schedule.horizon_minutes, 180);
    assert!(!schedule.is_empty());
    assert!(schedule.plants().next().is_some());
    assert!(schedule.harvests().next().is_some());
    assert!(schedule.items.iter().all(|item| item.at_minute <= 180));
    assert!(schedule.nectar_projection.contains_key(&NectarType::Comforting));
    assert!(schedule.nectar_projection.contains_key(&NectarType::Motivating));

    // Executor builds an executable queue and runs plant/harvest cycles.
    let mut executor = PlanterExecutor::new(config);
    let queue = executor.build_action_queue(180).expect("action queue");
    assert!(matches!(
        queue.first(),
        Some(PlanterExecutionAction::Plan {
            horizon_minutes: 180
        })
    ));
    assert!(queue
        .iter()
        .any(|action| matches!(action, PlanterExecutionAction::Plant { .. })));
    assert!(queue
        .iter()
        .any(|action| matches!(action, PlanterExecutionAction::Harvest { .. })));

    let plant = executor
        .plant(PlanterKind::Candy, "clover", 10.0, None)
        .expect("plant");
    assert!(plant.is_active());
    assert_eq!(executor.active_plant_count(), 1);
    assert!(executor
        .runtime()
        .cycles
        .iter()
        .any(|cycle| cycle.combo_id == "candy/clover" && cycle.in_flight_cycle));

    let harvest = executor
        .harvest(&plant.uid, 100.0, None)
        .expect("harvest");
    assert_eq!(harvest.planter, PlanterKind::Candy);
    assert_eq!(harvest.field, "clover");
    assert!(harvest.amount > 0.0);
    assert_eq!(executor.active_plant_count(), 0);
    assert!((executor.total_nectar_gained() - harvest.amount).abs() < 1e-5);
    assert!(executor.nectar_gained_for(NectarType::Comforting) >= 0.0);

    // Reconciliation detects missing/extra planters and queues searches.
    let mut runtime_inventory = BTreeMap::new();
    runtime_inventory.insert(PlanterKind::Candy, 2);
    runtime_inventory.insert(PlanterKind::Hydroponic, 1);
    executor.runtime_mut().inventory = runtime_inventory;
    let mut detected = BTreeMap::new();
    detected.insert(PlanterKind::Candy, 1);
    detected.insert(PlanterKind::Hydroponic, 1);
    detected.insert(PlanterKind::Paper, 1);
    let reconciliation = executor.reconcile_inventory(&detected);
    assert_eq!(reconciliation.missing.get(&PlanterKind::Candy), Some(&1));
    assert_eq!(reconciliation.extra.get(&PlanterKind::Paper), Some(&1));
    assert_eq!(reconciliation.matched.get(&PlanterKind::Hydroponic), Some(&1));
    assert!(reconciliation.changed);
    assert!(executor.pending_actions().iter().any(|action| matches!(
        action,
        PlanterExecutionAction::SearchMissing {
            planter: PlanterKind::Candy,
            ..
        }
    )));

    // Executing a queued plant then harvest yields engine outcomes.
    let mut runner = PlanterExecutor::new(studio_config());
    runner.enqueue(PlanterExecutionAction::Plant {
        planter: PlanterKind::Candy,
        field: "clover".to_owned(),
        slot: 0,
        combo_id: Some("clover_candy".to_owned()),
    });
    runner.enqueue(PlanterExecutionAction::Harvest {
        planter: PlanterKind::Candy,
        field: "clover".to_owned(),
        slot: 0,
        combo_id: Some("clover_candy".to_owned()),
        loot: false,
    });
    assert!(matches!(
        runner.execute_next_action(0.0, None, None).unwrap(),
        Some(PlanterExecuted::Planted(_))
    ));
    assert!(matches!(
        runner.execute_next_action(90.0, None, None).unwrap(),
        Some(PlanterExecuted::Harvested(_))
    ));
    assert!(runner.execute_next_action(91.0, None, None).unwrap().is_none());
}

#[test]
fn quests_inventory_and_collect_scheduler_pipeline() {
    // QuestController: OCR ingestion, calibration, queue actions.
    let now = 1_000_000;
    let settings = QuestSettings {
        enabled: true,
        ..QuestSettings::default()
    };
    let mut quests = QuestController::new(settings);
    let calibration = ScrollCalibration {
        track_top_y: 100.0,
        track_bottom_y: 500.0,
        thumb_height_px: 80.0,
        calibrated_at_ms: now,
    };
    quests.set_calibration(calibration).expect("calibration");
    let lines: Vec<String> = [
        "Polar Pollen Drive",
        "Collect 50,000 Pollen in Sunflower Field (10,000/50,000)",
        "Panda Bamboo Snack",
        "Collect 300 Pollen in Bamboo Field (0/300)",
    ]
    .iter()
    .map(|line| (*line).to_owned())
    .collect();
    let parsed = quests.apply_ocr_lines(&lines, now);
    assert_eq!(parsed.len(), 2);
    assert_eq!(quests.quests().len(), 2);
    quests.add_to_skip_list(BearGiver::PandaBear, "Panda Bamboo Snack");
    let first = quests.next_action(now);
    assert!(matches!(first, QuestAction::Skip { .. } | QuestAction::WorkObjective { .. }));
    // Drain skip actions until a work objective appears.
    let mut saw_work = false;
    for _ in 0..6 {
        match quests.next_action(now) {
            QuestAction::WorkObjective { field, kind } => {
                assert_eq!(kind, QuestWorkKind::Pollen);
                assert_eq!(field, "sunflower");
                saw_work = true;
                break;
            }
            QuestAction::Skip { .. } | QuestAction::ScrollToRow { .. } => {}
            other => panic!("unexpected quest action {other:?}"),
        }
    }
    assert!(saw_work);

    // InventoryScannerState: scroll to top, ingest OCR rows, finish, and diff.
    let mut scanner = InventoryScannerState::new(InventoryScannerConfig::default());
    scanner.begin_scan(1_000).unwrap();
    assert!(matches!(
        scanner.observe_scroll_to_top(120.0, 1_100).unwrap(),
        ScrollToTopOutcome::KeepScrolling { .. }
    ));
    assert!(matches!(
        scanner.observe_scroll_to_top(1.0, 1_200).unwrap(),
        ScrollToTopOutcome::AtTop { .. }
    ));
    let accepted = scanner
        .ingest_ocr(
            &[
                RawItemCount::new("Blue Extract", 120, 0.95),
                RawItemCount::new("Star Jelly", 6, 0.9),
                RawItemCount::new("Gumdrops", 250, 0.99).with_id("gumdrop"),
            ],
            1_300,
        )
        .unwrap();
    assert_eq!(accepted, 3);
    let snapshot = scanner.finish_scan(2_000).unwrap();
    assert!(snapshot.readable);
    assert_eq!(snapshot.count_of("Blue Extract"), Some(120));
    assert!(snapshot.has_at_least("star_jelly", 5));
    assert_eq!(scanner.phase(), nectarpilot_engine::inventory::ScanPhase::Finished);
    assert_eq!(scanner.scans_completed(), 1);

    // Second scan: detect gains/losses.
    scanner.begin_scan(3_000).unwrap();
    scanner.observe_scroll_to_top(0.0, 3_100).unwrap();
    scanner
        .ingest_ocr(
            &[
                RawItemCount::new("Blue Extract", 100, 0.95),
                RawItemCount::new("Star Jelly", 8, 0.9),
            ],
            3_200,
        )
        .unwrap();
    scanner.finish_scan(3_300).unwrap();
    let deltas = scanner.deltas();
    let by_id: BTreeMap<&str, i64> = deltas
        .iter()
        .map(|delta| (delta.id.as_str(), delta.delta))
        .collect();
    assert_eq!(by_id.get("blue_extract"), Some(&-20));
    assert_eq!(by_id.get("star_jelly"), Some(&2));
    assert_eq!(by_id.get("gumdrop"), Some(&-250));

    // CollectScheduler: boss > dispenser > bug priority and success cooldowns.
    let t0 = 1_000_000i64;
    let mut config = CollectConfig::default();
    config.enable_boss(BossKind::MondoChick);
    config.enable_dispenser(DispenserKind::Strawberry);
    config.enable_dispenser(DispenserKind::Blueberry);
    config.enable_bug(nectarpilot_engine::collect::BugKind::Ladybug);
    let mut scheduler = CollectScheduler::new(config).unwrap();
    let boss = scheduler.next_action(t0, "sunflower");
    assert_eq!(
        boss,
        CollectAction::FightBoss {
            boss: BossKind::MondoChick,
            field: "mountain_top".to_owned()
        }
    );
    assert!(scheduler.mark_success(&boss, t0));
    let dispenser = scheduler.next_action(t0, "sunflower");
    assert_eq!(
        dispenser,
        CollectAction::CollectDispenser {
            dispenser: DispenserKind::Blueberry
        }
    );
    scheduler.mark_success(&dispenser, t0);
    let strawberry = scheduler.next_action(t0, "sunflower");
    assert_eq!(
        strawberry,
        CollectAction::CollectDispenser {
            dispenser: DispenserKind::Strawberry
        }
    );
    scheduler.mark_success(&strawberry, t0);
    let bug = scheduler.next_action(t0, "sunflower");
    assert!(matches!(bug, CollectAction::RunBug { .. }));
    let backoff = scheduler.mark_failure(&bug, t0);
    assert!(backoff > 0);
    scheduler.mark_success(&bug, t0 + backoff);
    assert_eq!(scheduler.consecutive_failures(bug.target().unwrap()), 0);
}

#[test]
fn memory_match_solver_clears_board_and_last_turn_gamble() {
    // Full board clear with perfect recall.
    let mut solver = MemoryMatchSolver::new(MemoryMatchTier::Basic);
    solver.open_grid(0);
    solver.set_loot_lists(Vec::<String>::new(), vec!["golden_egg".to_owned()]);
    let board: [&str; 16] = [
        "a", "b", "c", "d", "e", "f", "g", "h", "a", "b", "c", "d", "e", "f", "g", "h",
    ];
    let mut moves = 0;
    loop {
        moves += 1;
        assert!(moves < 500, "solver did not converge");
        match solver.next_move() {
            MemoryMatchMove::FirstPick { tile } => {
                assert!(solver.state().tile(tile).unwrap().is_closed());
                solver.observe_first_pick(tile, board[tile], 0.95).unwrap();
            }
            MemoryMatchMove::SecondPick { tile } => {
                assert!(solver.state().tile(tile).unwrap().is_closed());
                let outcome = solver
                    .observe_second_pick(tile, board[tile], 0.95)
                    .unwrap();
                assert!(matches!(
                    outcome,
                    SecondPickOutcome::Matched | SecondPickOutcome::Mismatch
                ));
            }
            MemoryMatchMove::Idle => break,
            other => panic!("unexpected move during board clear: {other:?}"),
        }
    }
    assert_eq!(solver.state().pairs_found(), 8);
    assert_eq!(solver.state().pairs_remaining(), 0);
    assert!(solver.state().tiles().iter().all(|tile| tile.is_matched()));

    // Last-turn high-priority gamble.
    let mut gamble = MemoryMatchSolver::new(MemoryMatchTier::Basic);
    gamble.set_loot_lists(Vec::<String>::new(), vec!["golden_egg".to_owned()]);
    gamble.open_grid(0);
    let golden_tile = 5usize;
    let item_for = |tile: usize| -> String {
        if tile == golden_tile {
            "golden_egg".to_owned()
        } else {
            format!("junk_{tile}")
        }
    };
    // Spend 9 of the 10 turns on deliberate mismatches.
    for _ in 0..(MemoryMatchTier::Basic.max_turns() - 1) {
        let first = match gamble.next_move() {
            MemoryMatchMove::FirstPick { tile } => tile,
            other => panic!("expected FirstPick while spending turns, got {other:?}"),
        };
        gamble
            .observe_first_pick(first, &item_for(first), 0.9)
            .unwrap();
        let second = match gamble.next_move() {
            MemoryMatchMove::SecondPick { tile } => tile,
            other => panic!("expected SecondPick while spending turns, got {other:?}"),
        };
        let outcome = gamble
            .observe_second_pick(second, &item_for(second), 0.9)
            .unwrap();
        assert_eq!(outcome, SecondPickOutcome::Mismatch);
    }
    assert_eq!(gamble.state().turns_left(), 1);
    assert_eq!(
        gamble.next_move(),
        MemoryMatchMove::GambleFirstPick {
            tile: golden_tile,
            item_id: "golden_egg".to_owned()
        }
    );
}

#[test]
fn hop_controllers_server_vic_and_mondo_flows() {
    // Server hop: rate limit, failure backoff, target verification, cap.
    let t0 = 1_000_000i64;
    let config = ServerHopConfig {
        enabled: true,
        min_delay_between_hops_ms: 10_000,
        max_hops: 3,
        stop_at_night: true,
        target_server: Some("job-abc123".to_owned()),
        base_backoff_ms: 1_000,
        max_backoff_ms: 3_500,
        max_consecutive_failures: 4,
        join_empty: true,
    };
    let mut server_hop = ServerHopController::new(config);
    assert_eq!(
        server_hop.next_hop(t0, true),
        ServerHopDecision::Stopped {
            reason: ServerHopStopReason::Night
        }
    );
    let hop = server_hop.next_hop(t0, false);
    assert_eq!(
        hop,
        ServerHopDecision::Hop {
            attempt: 1,
            target: Some("job-abc123".to_owned())
        }
    );
    assert_eq!(server_hop.next_hop(t0 + 500, false), ServerHopDecision::AwaitingResult);
    assert_eq!(
        server_hop.verify_joined_server("job-other"),
        JoinVerification::WrongServer {
            expected: "job-abc123".to_owned(),
            observed: "job-other".to_owned()
        }
    );
    assert_eq!(server_hop.record_failure(ServerHopFailure::WrongServer, t0), 1_000);
    assert_eq!(
        server_hop.next_hop(t0 + 999, false),
        ServerHopDecision::Backoff { wait_ms: 1 }
    );
    assert_eq!(server_hop.record_failure(ServerHopFailure::ServerFull, t0 + 1_000), 2_000);
    assert_eq!(
        server_hop.confirm_joined("job-other", t0 + 2_000),
        Err(ServerHopFailure::WrongServer)
    );
    assert_eq!(server_hop.total_failures(), 3);
    assert_eq!(
        server_hop.confirm_joined(" JOB-ABC123 ", t0 + 3_000),
        Ok(JoinVerification::Match)
    );
    assert_eq!(server_hop.consecutive_failures(), 0);
    assert_eq!(server_hop.hop_successes(), 1);
    assert!(server_hop.should_hop_for_empty(12));
    assert!(!server_hop.should_hop_for_empty(0));

    // Vic hop: search rotation, battle lifecycle, remote detection + hive claim.
    let mut vic = VicHopController::new(VicHopConfig {
        enabled: true,
        search_timeout_secs: 10,
        battle_timeout_secs: 30,
        hop_timeout_secs: 20,
        claim_hive: true,
        ..VicHopConfig::default()
    });
    assert_eq!(
        vic.tick(t0, false),
        VicHopAction::Search {
            field: "cactus".to_owned()
        }
    );
    assert!(matches!(vic.phase(), VicHopPhase::Searching { .. }));
    assert_eq!(
        vic.tick(t0 + 10_000, false),
        VicHopAction::TimedOut {
            kind: VicTimeoutKind::Search
        }
    );
    let detected = vic.on_vicious_detected("rose", t0 + 11_000);
    assert_eq!(
        detected,
        VicHopAction::BroadcastDetection {
            field: "rose".to_owned(),
            message: "Vicious Bee Detected!".to_owned()
        }
    );
    assert_eq!(vic.on_battle_finished(true, t0 + 15_000), 1);
    assert_eq!(vic.lifetime_vics(), 1);
    assert_eq!(
        vic.on_remote_detection("rose", "server-1", t0 + 16_000),
        Ok(VicHopAction::JoinServer {
            server: "server-1".to_owned()
        })
    );
    assert_eq!(
        vic.on_server_joined("server-1", t0 + 17_000),
        Some(VicHopAction::ClaimHive)
    );
    assert!(vic.hive_claimed());
    assert!(matches!(
        vic.on_battle_started("   ", t0),
        Err(VicHopError::EmptyField)
    ));

    // Mondo hop: minute-of-hour window, join, wait, detect, kill, loot, finish.
    const HOUR_START_MS: i64 = 1_767_225_600_000;
    const MINUTE_MS: i64 = 60_000;
    let mut mondo = MondoHopController::new(MondoHopConfig {
        enabled: true,
        loot_seconds: 10,
        loot_ai: true,
        loot_priority: vec!["egg".to_owned(), "strawberry".to_owned()],
        kill_timeout_secs: 60,
        ..MondoHopConfig::default()
    });
    let join_at = HOUR_START_MS + 14 * MINUTE_MS + 40_000;
    assert_eq!(mondo.window_at(join_at).spawn_at_ms, HOUR_START_MS + 15 * MINUTE_MS);
    assert_eq!(mondo.tick(join_at), MondoHopAction::JoinMondoServer);
    assert_eq!(
        mondo.on_server_joined(join_at),
        MondoHopAction::WaitForMondo { wait_ms: 20_000 }
    );
    let after_spawn = HOUR_START_MS + 15 * MINUTE_MS + 10_000;
    assert_eq!(
        mondo.tick(after_spawn),
        MondoHopAction::WaitForMondo { wait_ms: 170_000 }
    );
    assert_eq!(mondo.on_mondo_detected(after_spawn), MondoHopAction::Kill);
    let killed_at = after_spawn + 20_000;
    assert_eq!(
        mondo.on_mondo_killed(killed_at),
        MondoHopAction::Loot {
            seconds: 10,
            use_ai: true,
            priority: vec!["egg".to_owned(), "strawberry".to_owned()]
        }
    );
    assert_eq!(
        mondo.tick(killed_at + 10_000),
        MondoHopAction::LootingFinished
    );
    assert_eq!(mondo.lifetime_mondos(), 1);
    let filtered = mondo.filter_loot(&["honey", "egg", "pollen", "strawberry", "nectar"]);
    assert_eq!(filtered, vec!["egg", "strawberry", "honey", "pollen", "nectar"]);
}

#[test]
fn rbc_tad_sync_and_afb_conflict_suppression() {
    // RBC round lifecycle, field rotation, and alt assignment.
    let mut rbc = RbcController::new(RbcConfig {
        enabled: true,
        navigation_mode: FieldNavigationMode::EasyHard,
        switch_threshold: 2,
        detect_quest_after_round: 2,
        max_alts_on_field: 2,
        ..RbcConfig::default()
    })
    .expect("rbc config");
    assert_eq!(rbc.next_action(), RbcAction::GatherField { field: "dandelion".to_owned() });
    assert_eq!(rbc.start_round(0), Ok(RbcAction::WaitRound));
    assert!(rbc.on_round_completed(1).unwrap().is_empty());
    assert_eq!(rbc.start_round(2), Ok(RbcAction::WaitRound));
    assert_eq!(
        rbc.on_round_completed(3).unwrap(),
        vec![
            RbcAction::DetectQuest,
            RbcAction::GatherField {
                field: "pineapple".to_owned()
            }
        ]
    );
    assert_eq!(
        rbc.assign_alt(1, "rose"),
        Ok(RbcAction::MoveAlt {
            slot: 1,
            field: "rose".to_owned()
        })
    );
    assert_eq!(rbc.alts_on_field("rose"), 1);
    let mut fuzzy = RbcController::new(RbcConfig {
        enabled: true,
        role: RbcRole::FuzzyAlt,
        ..RbcConfig::default()
    })
    .unwrap();
    assert_eq!(fuzzy.next_action(), RbcAction::Idle);

    // TADSync Main -> Alt redirect broadcast/application.
    let mut main = TadSyncController::new(TadSyncConfig {
        enabled: true,
        role: TadSyncRole::Main,
        glitter_extension: true,
        ..TadSyncConfig::default()
    })
    .unwrap();
    let broadcast = main
        .on_main_boost_detected("Pine Tree", T0)
        .unwrap()
        .expect("broadcast");
    assert_eq!(
        broadcast,
        TadSyncBroadcast::Redirect {
            field: "pine_tree".to_owned(),
            sent_at_ms: T0
        }
    );
    assert_eq!(
        main.on_main_boost_expired(T0 + 1_000),
        Some(TadSyncBroadcast::ClearRedirect {
            previous_field: "pine_tree".to_owned(),
            sent_at_ms: T0 + 1_000
        })
    );

    let mut alt = TadSyncController::new(TadSyncConfig {
        enabled: true,
        role: TadSyncRole::Alt,
        use_pine_alt_pattern: true,
        ..TadSyncConfig::default()
    })
    .unwrap();
    assert_eq!(
        alt.on_redirect_received("Pine Tree", T0),
        TadSyncDecision::Applied {
            field: "pine_tree".to_owned(),
            action: TadAltAction::RedirectRbc {
                field: "pine_tree".to_owned()
            }
        }
    );
    assert!(alt.should_use_alt_pattern("pine_tree"));
    assert!(!alt.should_use_alt_pattern("rose"));

    // AFB conflict suppression on the alt.
    assert_eq!(alt.set_afb_state(true, Some("Rose")), None);
    assert!(alt.afb().overrides("rose"));
    assert_eq!(
        alt.on_redirect_received("Rose", T0 + 100),
        TadSyncDecision::SuppressedByAfb {
            field: "rose".to_owned(),
            afb_field: Some("rose".to_owned())
        }
    );
    assert_eq!(alt.counters().redirects_suppressed, 1);
    // Non-conflicting redirect still applies.
    assert!(matches!(
        alt.on_redirect_received("bamboo", T0 + 200),
        TadSyncDecision::Applied { .. }
    ));
    // Local AFB on the active redirect field clears it.
    assert_eq!(
        alt.set_afb_state(true, Some("bamboo")),
        Some(TadSyncDecision::RedirectCleared {
            previous_field: Some("bamboo".to_owned())
        })
    );
    assert_eq!(alt.active_redirect(), None);

    // Glitter extension timeline.
    main.track_boost_window("bamboo", T0, 600).unwrap();
    let expires = T0 + 600_000;
    let trigger = expires - 70_000;
    assert_eq!(
        main.glitter_tick(trigger),
        Some(GlitterAction::UseGlitter {
            field: "bamboo".to_owned(),
            boost_expires_at_ms: expires,
            remaining_ms: 70_000
        })
    );
    assert!(main.mark_glitter_used(trigger));
    assert_eq!(main.glitter_tick(trigger + 1_000), None);
}

#[test]
fn boosts_hotbar_jelly_and_redacted_session_report() {
    // AutoFieldBoostController: booster -> dice -> glitter priority.
    let mut boost = AutoFieldBoostController::new(AutoFieldBoostConfig {
        enabled: true,
        boost_every_secs: 1,
        ..AutoFieldBoostConfig::default()
    })
    .unwrap();
    let inventory = BoostInventory::new(2, 2, 1);
    assert_eq!(
        boost.next_action("rose", &inventory, T0),
        AutoBoostAction::UseBooster {
            field: "rose".to_owned()
        }
    );
    boost.on_boost_ended();
    assert_eq!(
        boost.next_action("rose", &inventory, T0 + 1_000),
        AutoBoostAction::UseDice {
            field: "rose".to_owned()
        }
    );
    boost.on_boost_ended();
    assert_eq!(
        boost.next_action("rose", &inventory, T0 + 2_000),
        AutoBoostAction::UseDice {
            field: "rose".to_owned()
        }
    );
    boost.on_boost_ended();
    assert_eq!(
        boost.next_action("rose", &inventory, T0 + 3_000),
        AutoBoostAction::UseGlitter {
            field: "rose".to_owned()
        }
    );
    assert_eq!(boost.total_used(), 4);

    // HotbarScheduler picks due slots in order and respects intervals.
    let mut hotbar = HotbarScheduler::new();
    hotbar.bind(2, "Star Jelly", 30, 10).unwrap();
    hotbar.bind(1, "Gumdrop", 5, 20).unwrap();
    hotbar.bind(3, "Smoothie", 60, 60).unwrap();
    hotbar.set_enabled(3, false).unwrap();
    assert_eq!(
        hotbar.next_action(T0),
        HotbarAction::UseSlot {
            slot: 1,
            item: "Gumdrop".to_owned()
        }
    );
    hotbar.mark_used(1, T0).unwrap();
    assert_eq!(
        hotbar.next_action(T0 + 1_000),
        HotbarAction::UseSlot {
            slot: 2,
            item: "Star Jelly".to_owned()
        }
    );
    hotbar.mark_used(2, T0 + 1_000).unwrap();
    assert_eq!(hotbar.next_action(T0 + 2_000), HotbarAction::Idle);
    assert_eq!(hotbar.remaining_ms(1, T0 + 5_000).unwrap(), 15_000);

    // AutoJellyController hard safety cap.
    let mut jelly = AutoJellyController::new(AutoJellyConfig {
        enabled: true,
        max_jellies: 2,
        bee_types: vec!["Tadpole".to_owned()],
        ..AutoJellyConfig::default()
    })
    .unwrap();
    assert_eq!(
        jelly.next_action(),
        AutoJellyAction::UseJelly {
            use_index: 1,
            remaining_budget: 1
        }
    );
    assert_eq!(
        jelly.observe_roll(&JellyRollObservation::new("Basic Bee")),
        Ok(None)
    );
    assert_eq!(
        jelly.next_action(),
        AutoJellyAction::UseJelly {
            use_index: 2,
            remaining_budget: 0
        }
    );
    jelly
        .observe_roll(&JellyRollObservation::new("Basic Bee"))
        .unwrap();
    assert_eq!(
        jelly.next_action(),
        AutoJellyAction::Stop {
            reason: JellyStopReason::SafetyCapReached { cap: 2 }
        }
    );
    assert!(jelly.is_stopped());

    // SessionTracker + redacted report preview.
    let secret_webhook = "https://discord.com/api/webhooks/123456789/abcdefTOKENvalue";
    let mut tracker = SessionTracker::new(
        &format!("Main {secret_webhook}"),
        "Bearer superSecretToken123",
        T0,
    );
    tracker.record_honey_gain(7_200, T0 + 1_000);
    tracker.record_pollen(50_000, T0 + 1_000);
    tracker.record_tokens(420, T0 + 1_000);
    tracker.record_quest_completed(T0 + 2_000);
    tracker.record_planter_harvest(T0 + 2_000);
    tracker.record_bug_kill("Ladybug", T0 + 2_000);
    tracker.record_bug_kill_detailed("Werewolf", true, 42, T0 + 3_000);
    tracker.record_hop("Server full", 5, true, T0 + 4_000);
    tracker.record_nectar_snapshot(NectarSnapshot::new(5, 4, 3, 2, 1, T0 + 5_000));
    assert_eq!(tracker.current_session().unwrap().honey_collected, 7_200);
    assert_eq!(tracker.honey_per_hour(T0 + 3_600_000), 7_200.0);
    let preview = ReportPreview::from_tracker(&tracker, ReportTheme::Forest, true, T0 + 1_800_000);
    assert!(preview.redacted);
    assert!(preview.text.contains("NectarPilot Session Report"));
    assert!(preview.text.contains("Honey: 7,200"));
    assert!(preview.text.contains("[REDACTED]"));
    let payload_json = preview.payload_json();
    for haystack in [&preview.text, &payload_json] {
        assert!(!haystack.contains("abcdefTOKENvalue"));
        assert!(!haystack.contains("superSecretToken123"));
        assert!(!haystack.contains("discord.com/api/webhooks"));
    }
    // Webhook reporting stays disabled by default.
    let webhook = WebhookConfig::new(secret_webhook);
    assert!(!webhook.enabled);
    assert_eq!(webhook.redacted_url(), "[REDACTED]");
    let transport = nectarpilot_engine::reporting::RecordingWebhookTransport::new();
    let delivery = webhook.send(&preview, Some(&transport)).unwrap();
    assert!(!delivery.was_sent());
    assert_eq!(transport.count(), 0);
}

#[tokio::test]
async fn ipc_server_hosts_engine_and_syncs_ws_state() {
    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let state = new_app_state(AppConfig::default());
    let config = IpcServerConfig::loopback().with_port(0).with_token(token);
    let handle = start_ipc_server(config, state.clone())
        .await
        .expect("IPC server starts on loopback");
    let addr = handle.addr;

    // Subscribe to /ws/state and consume the preload batch.
    let mut ws = ws_connect(&handle.ws_url("/ws/state")).await;
    let preload = ws_next_json(&mut ws).await.expect("preload_batch");
    assert_eq!(preload["event"], json!("preload_batch"));
    assert!(preload["ops"].is_array());

    // Control.Status initial snapshot.
    let status = rpc_ok(addr, token, "Control", "Status", json!({})).await;
    assert_eq!(status["state"], json!("idle"));
    assert_eq!(status["dry_run"], json!(true));
    assert_eq!(status["kill_switch"], json!(false));

    // Health endpoint.
    let health = http_request(
        addr,
        "GET",
        "/api/health",
        &[("Authorization", &format!("Bearer {token}"))],
        None,
    )
    .await;
    assert_eq!(health.status, 200);
    let health_json: serde_json::Value = serde_json::from_str(&health.body).unwrap();
    assert_eq!(health_json["ok"], json!(true));

    // Control.Start -> captures -> engine_state WS event.
    let started = rpc_ok(addr, token, "Control", "Start", json!({})).await;
    assert_eq!(started["state"], json!("capturing"));
    let event = ws_next_event(&mut ws, "engine_state").await;
    assert_eq!(event["state"], json!("capturing"));
    assert_eq!(event["dry_run"], json!(true));

    let status = rpc_ok(addr, token, "Control", "Status", json!({})).await;
    assert_eq!(status["state"], json!("capturing"));
    assert_eq!(status["dry_run"], json!(true));

    // Control.KillSwitch -> stopped + kill_switch true + WS sync.
    let killed = rpc_ok(addr, token, "Control", "KillSwitch", json!({ "reason": "e2e" })).await;
    assert_eq!(killed["state"], json!("stopped"));
    assert_eq!(killed["kill_switch"], json!(true));
    let event = ws_next_event(&mut ws, "engine_state").await;
    assert_eq!(event["state"], json!("stopped"));
    assert_eq!(event["kill_switch"], json!(true));
    assert_eq!(state.store.get_path("state.kill_switch"), Some(json!(true)));

    // Control.ResetKillSwitch -> kill_switch cleared, still stopped.
    let reset = rpc_ok(addr, token, "Control", "ResetKillSwitch", json!({})).await;
    assert_eq!(reset["kill_switch"], json!(false));
    assert_eq!(reset["state"], json!("stopped"));
    let event = ws_next_event(&mut ws, "engine_state").await;
    assert_eq!(event["kill_switch"], json!(false));
    assert_eq!(state.store.get_path("state.kill_switch"), Some(json!(false)));

    // Control.Stop -> remains stopped, engine shared state matches.
    let stopped = rpc_ok(addr, token, "Control", "Stop", json!({})).await;
    assert_eq!(stopped["state"], json!("stopped"));
    assert_eq!(state.lock_engine().state(), EngineState::Stopped);
    assert_eq!(state.store.get_path("state.dry_run"), Some(json!(true)));

    handle.shutdown();
}
