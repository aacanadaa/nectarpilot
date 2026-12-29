// Rich clean-room mock state + offline JSON-RPC adapter.
// Used for standalone preview / screenshot checks and as the initial state
// before a live loopback IPC connection replaces it.

import { evaluateCurve, type Curve } from './curves';
import {
  FIELDS,
  LOOT_COMBOS,
  buildPlanterMatrix,
  defaultNectarCurrent,
  defaultNectarTargets,
  defaultPlanterTracks,
  fieldName,
  solvePlanterSchedule,
  type NectarId,
  type PlanterTrack,
} from './planters';
import {
  DEFAULT_PROFILE_KEY,
  PROFILE_KEYS,
  createInitialProfiles,
  getBaselineProfile,
  type ProfileKey,
} from './profiles';
import { cloneValue, type Store } from './store';
import { getTokenClass, type TokenCategory } from './tokens';
import { redactedJsonPreview, redactSecrets, redactText } from './redact';
import { uid } from './format';

export interface PatternMeta {
  id: string;
  label: string;
  kind: 'lua' | 'yaml';
  description: string;
}

export const PATTERNS: readonly PatternMeta[] = [
  { id: 'sunflower', label: 'Sunflower Sweep', kind: 'lua', description: 'Spiral sweep tuned for dense sunflower patches.' },
  { id: 'dandelion', label: 'Dandelion Drift', kind: 'lua', description: 'Wide drifting loops over dandelion clusters.' },
  { id: 'blue_flower', label: 'Blue Flower Arc', kind: 'lua', description: 'Arc sweeps that hug blue flower edges.' },
  { id: 'clover', label: 'Clover Lattice', kind: 'lua', description: 'Lattice path covering clover clusters evenly.' },
  { id: 'bamboo', label: 'Bamboo Rows', kind: 'lua', description: 'Row-by-row traversal of the bamboo grove.' },
  { id: 'pine_tree', label: 'Pine Zigzag', kind: 'lua', description: 'Zigzag route between pine tree tiers.' },
  { id: 'cactus', label: 'Cactus Circuit', kind: 'lua', description: 'Perimeter circuit around cactus spikes.' },
  { id: 'pumpkin', label: 'Pumpkin Patch', kind: 'lua', description: 'Patch-hopping pattern for pumpkin fields.' },
  { id: 'rose', label: 'Rose Petal Loop', kind: 'lua', description: 'Soft petal-shaped loop over rose rows.' },
  { id: 'spider', label: 'Spider Web', kind: 'lua', description: 'Radial web sweep around spider field.' },
  { id: 'coconut', label: 'Coconut Orbit', kind: 'lua', description: 'Orbiting route across coconut palms.' },
  { id: 'pepper', label: 'Pepper Ladder', kind: 'lua', description: 'Ladder traversal across pepper rows.' },
  { id: 'squares_drift', label: 'Squares Drift', kind: 'lua', description: 'Square drift chunks reusable across fields.' },
  { id: 'forage_loop', label: 'Forage Loop (YAML)', kind: 'yaml', description: 'Declarative forage loop with simple waypoints.' },
  { id: 'field_sweep', label: 'Field Sweep', kind: 'yaml', description: 'Generic back-and-forth field sweep.' },
  { id: 'sprinkler_shift', label: 'Sprinkler Shift', kind: 'yaml', description: 'Reposition around the nearest active sprinkler.' },
];

export const HOTBAR_ITEMS: readonly { id: string; label: string }[] = [
  { id: 'stinger', label: 'Stinger' },
  { id: 'coconut', label: 'Coconut' },
  { id: 'micro_converter', label: 'Micro-Converter' },
  { id: 'oil', label: 'Oil' },
  { id: 'enzymes', label: 'Enzymes' },
  { id: 'tropical_drink', label: 'Tropical Drink' },
  { id: 'glitter', label: 'Glitter' },
  { id: 'dice', label: 'Dice' },
  { id: 'jelly_beans', label: 'Jelly Beans' },
  { id: 'gumdrops', label: 'Gumdrops' },
  { id: 'moon_charm', label: 'Moon Charm' },
  { id: 'snowflake', label: 'Snowflake' },
];

export const BOOST_ITEMS: readonly { id: string; label: string }[] = [
  { id: 'red_extract', label: 'Red Extract' },
  { id: 'blue_extract', label: 'Blue Extract' },
  { id: 'glue', label: 'Glue' },
  { id: 'oil', label: 'Oil' },
  { id: 'enzymes', label: 'Enzymes' },
  { id: 'tropical_drink', label: 'Tropical Drink' },
  { id: 'all', label: 'All available' },
];

export interface RelayRole {
  id: string;
  label: string;
  description: string;
}

/** The 8 relay squad roles. */
export const RELAY_ROLES: readonly RelayRole[] = [
  { id: 'main', label: 'Main', description: 'Host account that owns the session and approves joins.' },
  { id: 'gatherer', label: 'Gatherer', description: 'Follows field redirects and gathers pollen.' },
  { id: 'planter', label: 'Planter', description: 'Plants, harvests, and reports planter timers.' },
  { id: 'collector', label: 'Collector', description: 'Clears dispensers, bugs, and ground loot.' },
  { id: 'booster', label: 'Booster', description: 'Applies field boosts and buffs on cadence.' },
  { id: 'scout', label: 'Scout', description: 'Scouts fields and reports server availability.' },
  { id: 'sync', label: 'Sync', description: 'Coordinates tadpole and glitter sync windows.' },
  { id: 'viewer', label: 'Viewer', description: 'Read-only observer; receives status only.' },
];

export interface RecordingDetection {
  id: string;
  classId: string;
  label: string;
  category: TokenCategory;
  bbox: [number, number, number, number];
  confidence: number;
  chosen: boolean;
  finalScore: number;
}

export interface RecordingScore {
  detectionId: string;
  classId: string;
  label: string;
  baseWeight: number;
  ageFactor: number;
  travelFactor: number;
  clusterFactor: number;
  confidenceFactor: number;
  finalScore: number;
  chosen: boolean;
}

export interface RecordingTick {
  index: number;
  t: number;
  frameTimeMs: number;
  detections: RecordingDetection[];
  scores: RecordingScore[];
}

export interface Recording {
  id: string;
  name: string;
  profile: ProfileKey;
  field: string;
  createdAt: string;
  fps: number;
  tickCount: number;
  notes: string;
  ticks: RecordingTick[];
}

function mulberry32(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const round = (value: number, digits = 2): number => {
  const factor = 10 ** digits;
  return Math.round(value * factor) / factor;
};

const RECORDING_POOLS: Record<ProfileKey, string[]> = {
  Blue: ['pop_star', 'tide_surge', 'guiding_star', 'golden_bubble', 'blue_boost', 'bubble', 'bloom', 'precise_mark', 'loot_drop', 'blueberry', 'bomb_plus', 'melody'],
  'Blue Eco': ['pop_star', 'tide_surge', 'guiding_star', 'bloom', 'bubble', 'honey', 'pollen', 'glitter', 'precise_mark', 'dice', 'blue_boost', 'blueberry'],
  Red: ['scorching_star', 'star_shower', 'impale', 'dark_flame', 'flame', 'red_boost', 'precise_mark', 'rare_token', 'loot_drop', 'strawberry', 'red_bomb', 'target_practice'],
  Mixed: ['pop_star', 'star_shower', 'precise_mark', 'loot_drop', 'impale', 'guiding_star', 'tide_surge', 'flame', 'rare_token', 'super_crit', 'bubble', 'honey_mark'],
  'All Hives': ['bloom', 'precise_mark', 'loot_drop', 'honey_mark', 'pollen_mark', 'festive_mark', 'rare_token', 'super_crit', 'bubble', 'red_boost', 'blue_boost', 'honey'],
};

function buildRecording(
  id: string,
  name: string,
  profileKey: ProfileKey,
  field: string,
  tickCount: number,
  seed: number,
  createdAt: string,
  notes: string,
): Recording {
  const profile = getBaselineProfile(profileKey);
  const pool = RECORDING_POOLS[profileKey];
  const curves = profile.curves as Record<string, Curve>;
  const weights = profile.base_token_weights;
  const ticks: RecordingTick[] = [];

  for (let tickIndex = 0; tickIndex < tickCount; tickIndex += 1) {
    const rng = mulberry32(seed + tickIndex * 9973);
    const detectionCount = 5 + (tickIndex % 3);
    const detections: RecordingDetection[] = [];
    const scores: RecordingScore[] = [];

    for (let j = 0; j < detectionCount; j += 1) {
      const classId = pool[(seed + tickIndex * 3 + j * 5) % pool.length];
      const meta = getTokenClass(classId);
      if (!meta) continue;
      const x = 42 + Math.floor(rng() * 470);
      const y = 48 + Math.floor(rng() * 210);
      const w = 34 + Math.floor(rng() * 34);
      const h = 28 + Math.floor(rng() * 30);
      const confidence = round(0.62 + rng() * 0.35, 2);
      const ageSec = round(rng() * 9, 2);
      const distance = Math.round(6 + rng() * 54);
      const clusterSize = 1 + Math.floor(rng() * 6);

      const baseWeight = weights[classId] ?? 1;
      const firstSeen = evaluateCurve(curves.first_seen_decay, ageSec);
      const urgency = evaluateCurve(curves.urgency_curve, Math.min(1, ageSec / Math.max(1, meta.defaultLifespan)));
      const ageFactor = round(firstSeen * (1 + urgency), 3);
      const travelPenalty = evaluateCurve(curves.travel_penalty, distance / 3);
      const travelFactor = round(1 - travelPenalty, 3);
      const clusterFactor = round(1 + evaluateCurve(curves.cluster_curve, clusterSize), 3);
      const confidenceFactor = round(0.5 + 0.5 * confidence, 3);
      const finalScore = round(baseWeight * ageFactor * travelFactor * clusterFactor * confidenceFactor, 3);
      const detectionId = `${id}-t${tickIndex}-d${j}`;

      detections.push({
        id: detectionId,
        classId,
        label: meta.label,
        category: meta.category,
        bbox: [x, y, w, h],
        confidence,
        chosen: false,
        finalScore,
      });
      scores.push({
        detectionId,
        classId,
        label: meta.label,
        baseWeight: round(baseWeight, 3),
        ageFactor,
        travelFactor,
        clusterFactor,
        confidenceFactor,
        finalScore,
        chosen: false,
      });
    }

    let bestIndex = 0;
    for (let i = 1; i < scores.length; i += 1) {
      if (scores[i].finalScore > scores[bestIndex].finalScore) bestIndex = i;
    }
    if (scores[bestIndex]) {
      scores[bestIndex].chosen = true;
      const chosenId = scores[bestIndex].detectionId;
      const detection = detections.find((d) => d.id === chosenId);
      if (detection) detection.chosen = true;
    }

    ticks.push({
      index: tickIndex,
      t: round(tickIndex / 10, 1),
      frameTimeMs: 21 + ((tickIndex * 7 + seed) % 16),
      detections,
      scores,
    });
  }

  return {
    id,
    name,
    profile: profileKey,
    field,
    createdAt,
    fps: 10,
    tickCount,
    notes,
    ticks,
  };
}

export function createMockState(now: number = Date.now()): Record<string, unknown> {
  const isoAgo = (minutes: number): string => new Date(now - minutes * 60_000).toISOString();
  const isoIn = (seconds: number): string => new Date(now + seconds * 1000).toISOString();

  const tracks = defaultPlanterTracks();
  const matrix = buildPlanterMatrix();
  const horizon = 240;

  const recordings: Recording[] = [
    buildRecording(
      'rec-blue-sweep',
      'Blue Field Sweep',
      'Blue',
      'blue_flower',
      24,
      11,
      isoAgo(340),
      'Captured while sweeping blue_flower with the Blue profile. Pop Star and Tide Surge dominate the chosen targets.',
    ),
    buildRecording(
      'rec-red-flame',
      'Red Flame Route',
      'Red',
      'pepper',
      18,
      29,
      isoAgo(190),
      'Pepper field flame route; Scorching Star and Impale score highest near the hub.',
    ),
    buildRecording(
      'rec-eco-drift',
      'Eco Sprinkler Drift',
      'Blue Eco',
      'cactus',
      14,
      47,
      isoAgo(75),
      'Low-travel eco drift around a sprinkler; long-lived blooms outrank short flames.',
    ),
  ];

  const members = [
    { id: 'm-main', name: 'HoneyPrime', role: 'main', hive: 'blue', status: 'online', trusted: true, lastSeenSec: 2, preset: 'Default' },
    { id: 'm-gather', name: 'CloverKid', role: 'gatherer', hive: 'blue', status: 'online', trusted: true, lastSeenSec: 4, preset: 'Blue Eco' },
    { id: 'm-planter', name: 'PetalPilot', role: 'planter', hive: 'mixed', status: 'online', trusted: true, lastSeenSec: 6, preset: 'Default' },
    { id: 'm-collect', name: 'FlameRider', role: 'collector', hive: 'red', status: 'online', trusted: false, lastSeenSec: 9, preset: 'Red Push' },
    { id: 'm-boost', name: 'SparkSupport', role: 'booster', hive: 'blue', status: 'idle', trusted: false, lastSeenSec: 24, preset: 'Default' },
    { id: 'm-scout', name: 'GlitterScout', role: 'scout', hive: 'all', status: 'offline', trusted: true, lastSeenSec: 410, preset: 'All Hives' },
  ];

  const pending = [
    { id: 'p-dewdrop', name: 'DewDrop', requestedRole: 'gatherer', hive: 'blue', requestedAt: isoAgo(2), note: 'Joined from LAN pairing code' },
    { id: 'p-helper', name: 'HiveHelper', requestedRole: 'viewer', hive: 'red', requestedAt: isoAgo(1), note: 'Requests view-only access' },
  ];

  const logs = [
    { id: 'log-01', ts: isoAgo(46), level: 'info', source: 'engine', message: 'NectarPilot engine initialised (dry-run capture, mock backend).' },
    { id: 'log-02', ts: isoAgo(44), level: 'info', source: 'vision', message: 'Loaded 67-class token taxonomy and smoothing window (2 frames).' },
    { id: 'log-03', ts: isoAgo(43), level: 'debug', source: 'script', message: 'Lua sandbox ready: instruction, step, sleep, recursion and wall-time budgets enforced.' },
    { id: 'log-04', ts: isoAgo(40), level: 'info', source: 'gather', message: 'Profile "Blue" selected · hive_color=blue · weights=67 classes.' },
    { id: 'log-05', ts: isoAgo(38), level: 'info', source: 'gather', message: 'Pattern sunflower loaded from config/patterns/lua/sunflower.lua.' },
    { id: 'log-06', ts: isoAgo(35), level: 'info', source: 'planters', message: 'Planter Studio solved 240 min horizon across 4 active tracks.' },
    { id: 'log-07', ts: isoAgo(32), level: 'warn', source: 'planters', message: 'Track track-candy is ready to harvest (loot window elapsed).' },
    { id: 'log-08', ts: isoAgo(29), level: 'info', source: 'collect', message: 'Bug run enabled for 4 of 6 bugs · loot groups: eggs, tickets, treats.' },
    { id: 'log-09', ts: isoAgo(26), level: 'info', source: 'relay', message: 'Relay hub stopped · loopback 127.0.0.1:39123 · AEAD ready (ChaCha20-Poly1305).' },
    { id: 'log-10', ts: isoAgo(23), level: 'warn', source: 'watchdog', message: 'Stall detector armed: 30s timeout, 5 consecutive errors, 600 actions/min budget.' },
    { id: 'log-11', ts: isoAgo(20), level: 'info', source: 'stats', message: 'Session statistics snapshot refreshed: honey/hr 342.8K.' },
    { id: 'log-12', ts: isoAgo(17), level: 'debug', source: 'ipc', message: 'No loopback backend detected on same origin; using offline preview state.' },
    { id: 'log-13', ts: isoAgo(12), level: 'info', source: 'gather', message: 'Candidate scored: Golden Bubble 3.78 × decays 0.91 × urgency 1.08 × cluster 1.15 → 4.27.' },
    { id: 'log-14', ts: isoAgo(8), level: 'info', source: 'collect', message: 'Quest turn-in ready for 3 bears; memory match basic mode idle.' },
    { id: 'log-15', ts: isoAgo(4), level: 'warn', source: 'remote', message: 'Remote control is disabled (opt-in). Pending access requests wait in the Relay window.' },
    { id: 'log-16', ts: isoAgo(1), level: 'info', source: 'system', message: 'UI connected in Offline Preview (Dry-Run). No OS input will be sent.' },
  ];

  const settings = {
    version: 1,
    activePreset: 'Default',
    presets: {
      Default: {
        name: 'Default',
        description: 'Balanced daily setup with dry-run capture and Blue gather profile.',
        updatedAt: isoAgo(600),
        config: {
          gather: { field: 'sunflower', pattern: 'sunflower', profile: DEFAULT_PROFILE_KEY },
          collect: { memoryMatchMode: 'basic' },
          tools: { autoJelly: true, rbc: true, hotbar: true },
          appearance: { theme: 'dark', colorScheme: 'amber' },
        },
      },
      'Eco Blue': {
        name: 'Eco Blue',
        description: 'Low-travel blue economy preset for long unattended sessions.',
        updatedAt: isoAgo(1440),
        config: {
          gather: { field: 'blue_flower', pattern: 'blue_flower', profile: 'Blue Eco' },
          collect: { memoryMatchMode: 'basic' },
          tools: { autoJelly: false, rbc: true, hotbar: true },
          appearance: { theme: 'dark', colorScheme: 'amber' },
        },
      },
      'Red Push': {
        name: 'Red Push',
        description: 'Red-hive flame route with field boost cadence for short bursts.',
        updatedAt: isoAgo(2880),
        config: {
          gather: { field: 'pepper', pattern: 'pepper', profile: 'Red' },
          collect: { memoryMatchMode: 'extreme' },
          tools: { autoJelly: true, rbc: false, hotbar: true },
          appearance: { theme: 'dark', colorScheme: 'rose' },
        },
      },
    },
    capture: {
      backend: 'auto',
      targetFps: 30,
      detectionFps: 10,
      dryRun: true,
      allowWindowCaptureFallback: true,
    },
    safety: {
      dryRunDefault: true,
      enableKillSwitch: true,
      killSwitchHotkey: 'F8',
      maxConsecutiveErrors: 5,
      maxActionsPerMinute: 600,
      launchDeadlockMinutes: 30,
      stallTimeoutSecs: 30,
      liveInputUnlocked: false,
    },
    appearance: {
      theme: 'dark',
      colorScheme: 'amber',
      reducedMotion: false,
      alwaysOnTop: false,
      backgroundOpacity: 0.96,
      fontFamily: 'system',
    },
    gather: {
      field: 'sunflower',
      pattern: 'sunflower',
      patternKind: 'lua',
      aiEnabled: true,
      boosts: {
        red_boost: false,
        blue_boost: false,
        white_boost: true,
        focus: true,
        melody: true,
        haste: false,
        rage: true,
        bear_morph: false,
        token_link: true,
        inspire: false,
      },
      settings: {
        movementTickMs: 100,
        maxMoveDistancePx: 900,
        stuckTimeoutSecs: 30,
        collectDistancePx: 140,
        returnToSprinkler: true,
        fieldRoutingMode: 'nearest',
        ultraMode: false,
      },
      conversion: {
        collectFlames: true,
        convertFlames: true,
        collectDupedTokens: true,
        collectPreciseMarks: true,
        convertPollenThreshold: 250_000,
        flameHeatThreshold: 0.85,
      },
      fieldDefaults: {
        defaultPattern: 'field_sweep',
        sprinklerType: 'supreme',
        autoPlant: true,
        collectGroundTokens: true,
      },
      ai: {
        profile: DEFAULT_PROFILE_KEY,
        scoreSample: {
          tokenId: 'pop_star',
          ageSec: 4,
          distanceStuds: 12,
          clusterSize: 4,
          confidence: 0.92,
        },
      },
    },
    profiles: createInitialProfiles(),
    collect: {
      dispensers: {
        fruits: true,
        passes: true,
        beesmas: false,
        fruitsFields: ['sunflower', 'strawberry', 'pineapple'],
        cadenceSec: 30,
      },
      bugs: {
        ladybug: { enabled: true, fields: { clover: true, strawberry: true, pineapple: true } },
        rhino_beetle: { enabled: true, fields: { cactus: true, rose: true, pine_tree: true } },
        ant: { enabled: true, fields: { sunflower: true, dandelion: true, mushroom: true } },
        fire_ant: { enabled: false, fields: { pepper: true, cactus: true, pineapple: true } },
        spider: { enabled: true, fields: { spider: true, bamboo: true } },
        mantis: { enabled: false, fields: { blue_flower: true, clover: true } },
      },
      bugsLootGroups: {
        eggs: true,
        tickets: true,
        treats: true,
        royalJelly: true,
        glitter: false,
        starJelly: false,
      },
      quests: {
        autoTurnIn: true,
        maxActive: 3,
        bears: {
          black_bear: { enabled: true, skips: ['Pollen', 'Blueberries'] },
          brown_bear: { enabled: true, skips: [] },
          polar_bear: { enabled: true, skips: ['Snowflakes'] },
          riley_bee: { enabled: true, skips: [] },
          bucko_bee: { enabled: true, skips: [] },
          onett: { enabled: false, skips: ['Sticker'] },
          spirit_bear: { enabled: true, skips: [] },
          gummy_bear: { enabled: false, skips: [] },
        },
      },
      buffs: {
        stickerStack: { enabled: true, targetStack: 50, minStack: 20 },
        hqBoosters: { enabled: true, blue: true, red: true, white: false, minMinutes: 5 },
        windShrine: { enabled: false, minStacks: 3, autoOffer: true },
      },
      bosses: {
        stump_snail: { enabled: true, autoJoin: true, minDelaySec: 60 },
        king_beetle: { enabled: false, autoJoin: true, minDelaySec: 45 },
        coconut_crab: { enabled: false, autoJoin: true, minDelaySec: 90 },
      },
      memoryMatch: {
        enabled: true,
        mode: 'basic',
        autoPlay: true,
        maxAttempts: 3,
        lootPriority: ['Gifted Egg', 'Sticker', 'Gingerbread Bear', 'Ticket', 'Treats', 'Royal Jelly'],
      },
    },
    tools: {
      autoJelly: {
        enabled: true,
        royalJelly: true,
        starJelly: false,
        maxBeeLevel: 4,
        keepGifted: true,
        keepEvent: true,
        onlyNonGifted: true,
        maxPerRun: 50,
        reserveRoyalJelly: 25,
      },
      fieldBoost: {
        enabled: false,
        item: 'red_extract',
        maxPerHour: 6,
        minHoneyReserve: 5_000_000,
        maxPerSession: 12,
        cadenceSec: 20,
        fields: ['sunflower', 'clover', 'pine_tree'],
      },
      rbc: {
        enabled: true,
        pattern: 'field_sweep',
        intervalSec: 45,
        targetField: 'blue_flower',
        alts: [
          { id: 'alt-1', name: 'Alt Bee', enabled: true, field: 'clover' },
          { id: 'alt-2', name: 'Scout Bee', enabled: false, field: 'pineapple' },
        ],
        fields: ['blue_flower', 'clover', 'pine_tree'],
      },
      tadSync: {
        enabled: true,
        targetField: 'blue_flower',
        intervalSec: 30,
        thresholdSec: 8,
        alts: [
          { id: 'alt-1', name: 'Alt Bee', enabled: true },
          { id: 'alt-2', name: 'Scout Bee', enabled: false },
        ],
        glitterExtend: { enabled: true, minGlitter: 10, extendSec: 20 },
      },
      vicHop: {
        enabled: false,
        intervalSec: 120,
        preferFields: ['cactus', 'rose'],
        autoServerHop: true,
        maxRetries: 3,
        searchFields: ['cactus', 'rose', 'pine_tree'],
        searchPlayers: 2,
      },
      mondoHop: {
        enabled: false,
        intervalSec: 90,
        minPlayers: 3,
        lootPriority: ['Gifted Egg', 'Star Jelly', 'Sticker', 'Tropical Drink', 'Micro-Converter'],
      },
      serverHop: {
        enabled: false,
        triggerEmpty: true,
        triggerLowPlayers: true,
        triggerAfterHours: false,
        afterHours: 4,
        minPlayers: 2,
        maxAttempts: 5,
        region: 'auto',
        cooldownSec: 60,
      },
      hotbar: {
        enabled: true,
        slots: [
          { slot: 1, item: 'stinger', trigger: 'on_cooldown', intervalSec: 12, enabled: true },
          { slot: 2, item: 'coconut', trigger: 'interval', intervalSec: 30, enabled: true },
          { slot: 3, item: 'micro_converter', trigger: 'low_buff', intervalSec: 20, enabled: true },
          { slot: 4, item: 'oil', trigger: 'interval', intervalSec: 45, enabled: false },
          { slot: 5, item: 'enzymes', trigger: 'interval', intervalSec: 60, enabled: false },
          { slot: 6, item: 'tropical_drink', trigger: 'on_cooldown', intervalSec: 40, enabled: true },
          { slot: 7, item: 'glitter', trigger: 'manual', intervalSec: 0, enabled: false },
        ],
      },
    },
    hotkeys: {
      start: 'F1',
      pause: 'F2',
      stop: 'F3',
      killSwitch: 'F8',
      captureMode: 'auto',
    },
    diagnostics: {
      logLevel: 'info',
      screenshotsOnMiss: false,
      saveQuestDebugFrames: false,
      captureTrace: false,
    },
    game: {
      moveSpeed: 28,
      snapToGrid: false,
      movementProfile: 'balanced',
      routingMode: 'nearest',
      join: {
        privateServerLink: '',
        fallbackToPublicServer: true,
        preferredHiveSlot: 1,
        hiveClaimMethod: 'detect',
        reconnectAfterHours: 0,
        placeId: 0,
      },
    },
    networking: {
      relayMode: 'local',
      relayBind: '127.0.0.1',
      relayPort: 39123,
      allowLan: false,
      aead: true,
      joinPolicy: 'approval',
      maxMembers: 8,
      selfHostedUrl: '',
      mdns: false,
      autoStart: false,
      autoConnect: false,
      remoteEnabled: false,
      requireSessionApproval: true,
      allowWebUi: true,
      remoteBind: '127.0.0.1',
      remotePort: 39124,
      telemetryEnabled: false,
      crashReports: false,
    },
    discord: {
      enabled: false,
      webhookUrl: '',
      hourlyReport: true,
      reportTheme: 'midnight',
      botPrefix: '!',
      richPresence: false,
    },
  };

  const state = {
    tab: 'gather',
    engine: {
      status: 'idle',
      dry_run: true,
      kill_switch: false,
      session_id: 'sess-demo-001',
      started_at: null as string | null,
      active_time_sec: 0,
      fps: 30,
      detection_fps: 10,
      capture_backend: 'auto',
      current_field: 'sunflower',
      current_pattern: 'sunflower',
      last_error: null as string | null,
    },
    remote_session: {
      active: false,
      permission: null as 'view' | 'control' | null,
      guest: '',
      since: null as string | null,
    },
    remoteRequests: [
      { id: 'rr-maple', guest: 'MapleScout', scope: 'view' as 'view' | 'control', ip: '127.0.0.1', requestedAt: isoAgo(3) },
      { id: 'rr-honey', guest: 'HoneyWarden', scope: 'control' as 'view' | 'control', ip: '127.0.0.1', requestedAt: isoAgo(1) },
    ],
    remoteAudit: [
      { id: 'aud-1', ts: isoAgo(95), actor: 'host', action: 'policy', detail: 'Remote control stays off by default; approvals required.' },
      { id: 'aud-2', ts: isoAgo(40), actor: 'host', action: 'denied', detail: 'Denied control request from UnknownGuest (127.0.0.1).' },
      { id: 'aud-3', ts: isoAgo(12), actor: 'system', action: 'blocked', detail: 'Protected paths remote.*, safety.*, relay.allow_lan and secrets are never remotely writable.' },
    ],
    relay: {
      mode: 'local',
      status: 'stopped',
      bind: '127.0.0.1',
      port: 39123,
      allowLan: false,
      aead: 'chacha20-poly1305',
      joinPolicy: 'approval',
      maxMembers: 8,
      selfHostedUrl: '',
      code: 'NECTAR-7F3A-92KD',
      codeRotatedAt: isoAgo(18),
      members,
      pending,
      bans: [{ id: 'ban-1', name: 'GreedyBee09', reason: 'Repeated join spam', at: isoAgo(180) }],
      redirects: [
        { id: 'red-1', ts: isoAgo(22), from: 'sunflower', to: 'blue_flower', by: 'HoneyPrime', reason: 'Blue field boost active', status: 'applied' },
        { id: 'red-2', ts: isoAgo(17), from: 'clover', to: 'strawberry', by: 'HoneyPrime', reason: 'Ladybug window', status: 'applied' },
        { id: 'red-3', ts: isoAgo(11), from: 'pine_tree', to: 'cactus', by: 'CloverKid', reason: 'Rhino beetle timer', status: 'applied' },
        { id: 'red-4', ts: isoAgo(6), from: 'blue_flower', to: 'pineapple', by: 'PetalPilot', reason: 'Planter harvest due', status: 'queued' },
        { id: 'red-5', ts: isoAgo(2), from: 'pepper', to: 'cactus', by: 'HoneyPrime', reason: 'Red boost expired', status: 'skipped' },
      ],
    },
    dashboard: {
      planters: [
        { id: 'track-clay', name: 'Clay · Sunflower', remainingSec: 18 * 60 + 30, totalSec: 60 * 60, status: 'growing', enabled: true },
        { id: 'track-candy', name: 'Candy · Clover', remainingSec: 0, totalSec: 90 * 60, status: 'ready', enabled: true },
        { id: 'track-hydro', name: 'Hydro · Pine Tree', remainingSec: 42 * 60, totalSec: 120 * 60, status: 'growing', enabled: true },
        { id: 'track-paper', name: 'Paper · Blue Flower', remainingSec: 9 * 60 + 30, totalSec: 60 * 60, status: 'growing', enabled: true },
      ],
      bugs: [
        { id: 'ladybug', name: 'Ladybug', remainingSec: 420, totalSec: 600, enabled: true, field: 'clover' },
        { id: 'rhino_beetle', name: 'Rhino Beetle', remainingSec: 0, totalSec: 480, enabled: true, field: 'cactus' },
        { id: 'ant', name: 'Ant', remainingSec: 250, totalSec: 420, enabled: true, field: 'sunflower' },
        { id: 'fire_ant', name: 'Fire Ant', remainingSec: 610, totalSec: 900, enabled: false, field: 'pepper' },
        { id: 'spider', name: 'Spider', remainingSec: 180, totalSec: 720, enabled: true, field: 'spider' },
        { id: 'mantis', name: 'Mantis', remainingSec: 840, totalSec: 1200, enabled: false, field: 'blue_flower' },
      ],
      dispensers: [
        { id: 'fruits', name: 'Dispenser · Fruits', remainingSec: 900, totalSec: 1800, enabled: true },
        { id: 'passes', name: 'Dispenser · Passes', remainingSec: 1320, totalSec: 2400, enabled: true },
        { id: 'beesmas', name: 'Dispenser · Beesmas', remainingSec: 2100, totalSec: 3600, enabled: false },
      ],
      quests: [
        { id: 'black_bear', name: 'Black Bear', progress: 4, total: 5, active: true, skipped: false },
        { id: 'brown_bear', name: 'Brown Bear', progress: 2, total: 5, active: true, skipped: false },
        { id: 'polar_bear', name: 'Polar Bear', progress: 3, total: 5, active: true, skipped: false },
        { id: 'riley_bee', name: 'Riley Bee', progress: 1, total: 5, active: false, skipped: false },
        { id: 'bucko_bee', name: 'Bucko Bee', progress: 2, total: 5, active: false, skipped: false },
        { id: 'onett', name: 'Onett', progress: 0, total: 5, active: false, skipped: false },
        { id: 'spirit_bear', name: 'Spirit Bear', progress: 5, total: 5, active: true, skipped: false },
        { id: 'gummy_bear', name: 'Gummy Bear', progress: 0, total: 5, active: false, skipped: false },
      ],
    },
    logs,
    studio: {
      activeProfile: DEFAULT_PROFILE_KEY as ProfileKey,
      selectedCurve: 'travel_penalty',
      activeRecordingId: 'rec-blue-sweep',
      selectedTick: 10,
      playing: false,
    },
  };

  const accounts = {
    activeAccount: 'Main',
    accounts: [
      { id: 'main', name: 'Main', hive: 'blue', preset: 'Default', enabled: true, status: 'online', role: 'main' },
      { id: 'alt-1', name: 'Alt Bee', hive: 'red', preset: 'Red Push', enabled: true, status: 'online', role: 'gatherer' },
      { id: 'alt-2', name: 'Scout Bee', hive: 'mixed', preset: 'Eco Blue', enabled: false, status: 'offline', role: 'scout' },
    ],
  };

  const hourly = [
    { label: '08:00', honey: 182_400, honeyPerHour: 281_000 },
    { label: '09:00', honey: 204_800, honeyPerHour: 296_500 },
    { label: '10:00', honey: 228_300, honeyPerHour: 318_200 },
    { label: '11:00', honey: 246_100, honeyPerHour: 331_400 },
    { label: '12:00', honey: 219_500, honeyPerHour: 304_900 },
    { label: '13:00', honey: 252_700, honeyPerHour: 342_800 },
    { label: '14:00', honey: 268_900, honeyPerHour: 356_100 },
    { label: '15:00', honey: 241_600, honeyPerHour: 327_500 },
    { label: '16:00', honey: 274_200, honeyPerHour: 371_500 },
    { label: '17:00', honey: 259_800, honeyPerHour: 348_900 },
    { label: '18:00', honey: 231_400, honeyPerHour: 322_600 },
    { label: '19:00', honey: 198_000, honeyPerHour: 289_700 },
  ];

  const nectarCurrent = defaultNectarCurrent();
  const nectarSeries = Array.from({ length: 12 }, (_, index) => {
    const progress = index / 11;
    return {
      label: `${55 - index * 5}m`,
      comforting: Math.round(18 + (nectarCurrent.comforting - 18) * progress),
      motivating: Math.round(28 + (nectarCurrent.motivating - 28) * progress),
      refreshing: Math.round(8 + (nectarCurrent.refreshing - 8) * progress),
      satisfying: Math.round(35 + (nectarCurrent.satisfying - 35) * progress),
      invigorating: Math.round(15 + (nectarCurrent.invigorating - 15) * progress),
    };
  });

  const statistics = {
    session: {
      id: 'sess-demo-001',
      startedAt: isoAgo(141),
      honey: 1_284_500,
      honeyPerHour: 342_800,
      sessionBestHoneyPerHour: 371_500,
      activeTimeSec: 8_472,
      nectarCollected: 128,
      tokensCollected: 4_820,
      tokensPerMin: 34.1,
      planterHarvests: 14,
      questsCompleted: 6,
      bugsDefeated: 27,
      uptimePct: 99.2,
    },
    hourly,
    history: [
      { date: '2026-12-22', honey: 4_120_000, hours: 11.2 },
      { date: '2026-12-23', honey: 3_680_000, hours: 9.8 },
      { date: '2026-12-24', honey: 4_540_000, hours: 12.4 },
      { date: '2026-12-25', honey: 2_980_000, hours: 8.1 },
      { date: '2026-12-26', honey: 4_860_000, hours: 12.9 },
      { date: '2026-12-27', honey: 5_102_000, hours: 13.6 },
      { date: '2026-12-28', honey: 1_284_500, hours: 2.4 },
    ],
  };

  const analytics = {
    nectarSeries,
    tokenCounts: [
      { label: 'Standard', value: 1_420, color: '#e5a123' },
      { label: 'Buff', value: 960, color: '#d98245' },
      { label: 'Mark', value: 540, color: '#9f7eb8' },
      { label: 'Blue', value: 620, color: '#5d9cc0' },
      { label: 'Red', value: 480, color: '#d4624d' },
      { label: 'Field FX', value: 420, color: '#6ca879' },
      { label: 'Special', value: 380, color: '#c79a4b' },
    ],
    fieldTime: [
      { field: 'sunflower', minutes: 42 },
      { field: 'blue_flower', minutes: 36 },
      { field: 'clover', minutes: 24 },
      { field: 'pine_tree', minutes: 18 },
      { field: 'pepper', minutes: 12 },
      { field: 'strawberry', minutes: 9 },
    ],
  };

  const plantersRoot = {
    enabled: true,
    horizonMinutes: horizon,
    maxConcurrent: 3,
    nectarTargets: defaultNectarTargets() as Record<NectarId, number>,
    nectarCurrent,
    matrix,
    selectedField: 'sunflower',
    activeCombo: 'balanced',
    lootCombos: LOOT_COMBOS,
    tracks,
    schedule: solvePlanterSchedule(tracks, horizon),
    selectedTrackId: 'track-clay',
    inventory: [
      { planter: 'clay', count: 4 },
      { planter: 'candy', count: 2 },
      { planter: 'hydro', count: 3 },
      { planter: 'paper', count: 5 },
      { planter: 'plastic', count: 2 },
      { planter: 'petal', count: 1 },
    ],
    lastReconciled: isoAgo(20),
    nextLootAt: isoIn(540),
  };

  return {
    settings,
    state,
    accounts,
    planters: plantersRoot,
    statistics,
    analytics,
    pathtest: { recordings },
  };
}

// ---------------------------------------------------------------------------
// Offline JSON-RPC adapter (mock backend)
// ---------------------------------------------------------------------------

export type RpcParams = Record<string, unknown> | undefined;
export type MockRpc = (namespace: string, method: string, params?: RpcParams) => Promise<unknown>;

class RpcError extends Error {
  code: string;
  constructor(code: string, message: string) {
    super(message);
    this.name = 'RpcError';
    this.code = code;
  }
}

function asRecord(value: unknown): Record<string, unknown> {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
}

function asString(value: unknown, fallback = ''): string {
  return typeof value === 'string' ? value : fallback;
}

function asNumber(value: unknown, fallback = 0): number {
  return typeof value === 'number' && Number.isFinite(value) ? value : fallback;
}

function asBoolean(value: unknown, fallback = false): boolean {
  return typeof value === 'boolean' ? value : fallback;
}

/** Create the offline mock JSON-RPC handler bound to a store instance. */
export function createMockRpc(store: Store): MockRpc {
  const get = (path: string): any => store.getPath(path);
  const set = (path: string, value: unknown): void => {
    store.setPath(path, value);
  };
  const append = (path: string, value: unknown): void => {
    try {
      store.appendPath(path, value);
    } catch {
      const existing = get(path);
      const next = Array.isArray(existing) ? [...existing, value] : [value];
      set(path, next);
    }
  };
  const log = (level: string, source: string, message: string): void => {
    append('state.logs', { id: uid('log'), ts: new Date().toISOString(), level, source, message });
    const logs = get('state.logs');
    if (Array.isArray(logs) && logs.length > 300) {
      set('state.logs', logs.slice(logs.length - 300));
    }
  };
  const audit = (action: string, detail: string, actor = 'host'): void => {
    append('state.remoteAudit', { id: uid('aud'), ts: new Date().toISOString(), actor, action, detail });
  };

  const handlers: Record<string, Record<string, (params: Record<string, unknown>) => unknown>> = {
    Control: {
      Start: () => {
        const engine = get('state.engine') ?? {};
        if (engine.kill_switch) throw new RpcError('kill_switch_latched', 'Kill switch is latched. Reset it before starting.');
        const dryRun = asBoolean(get('settings.capture.dryRun'), true);
        set('state.engine', {
          ...engine,
          status: 'running',
          dry_run: dryRun,
          started_at: engine.started_at ?? new Date().toISOString(),
          last_error: null,
        });
        log('success', 'engine', dryRun ? 'Session started in dry-run mode. No OS input will be sent.' : 'Session started in LIVE mode with explicit unlock.');
        return get('state.engine');
      },
      Pause: () => {
        const engine = get('state.engine') ?? {};
        if (engine.status === 'running') {
          set('state.engine.status', 'paused');
          log('info', 'engine', 'Session paused.');
        }
        return get('state.engine');
      },
      Stop: () => {
        const engine = get('state.engine') ?? {};
        set('state.engine', {
          ...engine,
          status: 'stopped',
          started_at: null,
        });
        log('info', 'engine', 'Session stopped; all automation halted.');
        return get('state.engine');
      },
      KillSwitch: () => {
        const engine = get('state.engine') ?? {};
        set('state.engine', {
          ...engine,
          status: 'killed',
          kill_switch: true,
        });
        set('settings.safety.liveInputUnlocked', false);
        log('error', 'safety', 'Kill switch triggered — all input halted immediately.');
        return get('state.engine');
      },
      ResetKillSwitch: () => {
        const engine = get('state.engine') ?? {};
        set('state.engine', {
          ...engine,
          kill_switch: false,
          status: engine.status === 'killed' ? 'idle' : engine.status,
        });
        log('warn', 'safety', 'Kill switch reset. Engine is idle.');
        return get('state.engine');
      },
      Status: () => ({ engine: get('state.engine'), offline: true }),
      HopServer: () => {
        log('info', 'hops', 'Server hop requested (dry-run: no Roblox client launch).');
        return { hopping: true, attempts: 1, note: 'dry-run' };
      },
      RefreshPlanterSchedule: () => {
        const tracks = (get('planters.tracks') ?? []) as PlanterTrack[];
        const horizon = asNumber(get('planters.horizonMinutes'), 240);
        const schedule = solvePlanterSchedule(tracks, horizon);
        set('planters.schedule', schedule);
        set('planters.lastReconciled', new Date().toISOString());
        log('info', 'planters', `Planter schedule refreshed for ${horizon} min horizon (${schedule.length} events).`);
        return schedule;
      },
      ClearPlanterSchedule: () => {
        set('planters.schedule', []);
        log('warn', 'planters', 'Planter schedule cleared.');
        return [];
      },
      TriggerReportPreview: () => {
        const session = get('statistics.session') ?? {};
        const webhook = asString(get('settings.discord.webhookUrl'));
        const status = asString(get('state.engine.status'), 'idle');
        const lines = [
          '**NectarPilot Session Report (preview)**',
          `- Engine: \`${status}\` · dry-run: \`${asBoolean(get('state.engine.dry_run'), true)}\``,
          `- Honey/hr: ${Number(session.honeyPerHour ?? 0).toLocaleString('en-US')}`,
          `- Active time: ${Math.round(Number(session.activeTimeSec ?? 0) / 60)} min`,
          `- Nectar collected: ${session.nectarCollected ?? 0} · Tokens: ${session.tokensCollected ?? 0}`,
          `- Quests completed: ${session.questsCompleted ?? 0} · Planter harvests: ${session.planterHarvests ?? 0}`,
          `- Webhook: ${webhook ? '[REDACTED]' : 'not configured'}`,
          '',
          '_Secrets are redacted. Nothing was sent._',
        ];
        const markdown = redactText(lines.join('\n'));
        log('info', 'report', 'Generated sanitized session report preview.');
        return { markdown, generatedAt: new Date().toISOString(), sent: false };
      },
    },
    Field: {
      ListFields: () => FIELDS,
      ListPatterns: () => PATTERNS,
      LoadPattern: (params) => {
        const id = asString(params.pattern, asString(params.id, 'sunflower'));
        const pattern = PATTERNS.find((entry) => entry.id === id);
        set('settings.gather.pattern', id);
        set('settings.gather.patternKind', pattern?.kind ?? 'lua');
        log('info', 'gather', `Pattern ${id} loaded (${pattern?.kind ?? 'lua'}).`);
        return { ok: true, pattern: id };
      },
      SavePattern: (params) => {
        log('info', 'script', `Pattern ${asString(params.pattern, asString(params.name, 'custom'))} saved to config/patterns.`);
        return { ok: true };
      },
      MoveAlt: (params) => {
        log('debug', 'gather', `Moved alt ${asString(params.id, asString(params.name, 'alt'))} ${asString(params.direction, 'down')}.`);
        return { ok: true };
      },
      ResetAlt: () => {
        log('info', 'gather', 'Alt rotation reset to default order.');
        return { ok: true };
      },
    },
    Preset: {
      List: () => Object.keys(asRecord(get('settings.presets'))),
      Create: (params) => {
        const name = asString(params.name).trim();
        if (!name) throw new RpcError('invalid_name', 'Preset name cannot be empty.');
        const presets = asRecord(get('settings.presets'));
        if (Object.prototype.hasOwnProperty.call(presets, name)) {
          throw new RpcError('exists', `Preset "${name}" already exists.`);
        }
        const config = params.fromPreset
          ? cloneValue(asRecord(presets[asString(params.fromPreset)]).config ?? {})
          : {
              gather: cloneValue(get('settings.gather')),
              collect: cloneValue(get('settings.collect')),
              tools: cloneValue(get('settings.tools')),
              appearance: cloneValue(get('settings.appearance')),
              game: cloneValue(get('settings.game')),
              networking: cloneValue(get('settings.networking')),
              discord: cloneValue(get('settings.discord')),
              hotkeys: cloneValue(get('settings.hotkeys')),
            };
        const next = {
          ...presets,
          [name]: {
            name,
            description: asString(params.description, 'Created from current configuration'),
            updatedAt: new Date().toISOString(),
            config: redactSecrets(config),
          },
        };
        set('settings.presets', next);
        log('info', 'presets', `Preset "${name}" created.`);
        return { name };
      },
      Duplicate: (params) => {
        const source = asString(params.source);
        const name = asString(params.name, `${source} Copy`).trim();
        const presets = asRecord(get('settings.presets'));
        if (!Object.prototype.hasOwnProperty.call(presets, source)) throw new RpcError('not_found', `Preset "${source}" not found.`);
        if (Object.prototype.hasOwnProperty.call(presets, name)) throw new RpcError('exists', `Preset "${name}" already exists.`);
        const copy = asRecord(cloneValue(presets[source]));
        set('settings.presets', { ...presets, [name]: { ...copy, name, updatedAt: new Date().toISOString() } });
        log('info', 'presets', `Preset "${source}" duplicated as "${name}".`);
        return { name };
      },
      Rename: (params) => {
        const from = asString(params.from);
        const to = asString(params.to).trim();
        const presets = asRecord(get('settings.presets'));
        if (!Object.prototype.hasOwnProperty.call(presets, from)) throw new RpcError('not_found', `Preset "${from}" not found.`);
        if (!to) throw new RpcError('invalid_name', 'New preset name cannot be empty.');
        if (from === to) return { name: to };
        if (Object.prototype.hasOwnProperty.call(presets, to)) throw new RpcError('exists', `Preset "${to}" already exists.`);
        const next: Record<string, unknown> = {};
        for (const [key, value] of Object.entries(presets)) {
          if (key === from) next[to] = { ...asRecord(value), name: to };
          else next[key] = value;
        }
        set('settings.presets', next);
        if (get('settings.activePreset') === from) set('settings.activePreset', to);
        log('info', 'presets', `Preset "${from}" renamed to "${to}".`);
        return { name: to };
      },
      Delete: (params) => {
        const name = asString(params.name);
        const presets = asRecord(get('settings.presets'));
        const keys = Object.keys(presets);
        if (!keys.includes(name)) throw new RpcError('not_found', `Preset "${name}" not found.`);
        if (keys.length <= 1) throw new RpcError('last_preset', 'At least one preset must remain.');
        if (get('settings.activePreset') === name) throw new RpcError('active_preset', 'Switch to another preset before deleting the active one.');
        const next = { ...presets };
        delete next[name];
        set('settings.presets', next);
        log('warn', 'presets', `Preset "${name}" deleted.`);
        return { ok: true };
      },
      ExportSanitized: (params) => {
        const name = asString(params.name, asString(get('settings.activePreset'), 'Default'));
        const presets = asRecord(get('settings.presets'));
        const preset = asRecord(presets[name]);
        const payload = {
          schema: 'nectarpilot.preset.v1',
          name,
          exportedAt: new Date().toISOString(),
          config: preset.config ?? {},
        };
        log('info', 'presets', `Exported sanitized preset "${name}" (secrets redacted).`);
        return redactedJsonPreview(payload);
      },
      Import: (params) => {
        const text = asString(params.text, asString(params.yaml, ''));
        let parsed: unknown;
        try {
          parsed = JSON.parse(text);
        } catch {
          throw new RpcError('parse_error', 'Import expects valid JSON preset text.');
        }
        const obj = asRecord(parsed);
        const presets = asRecord(get('settings.presets'));
        let baseName = asString(obj.name, 'Imported Preset').trim() || 'Imported Preset';
        let name = baseName;
        let counter = 2;
        while (Object.prototype.hasOwnProperty.call(presets, name)) {
          name = `${baseName} ${counter}`;
          counter += 1;
        }
        const config = redactSecrets(asRecord(obj.config ?? obj));
        set('settings.presets', {
          ...presets,
          [name]: {
            name,
            description: 'Imported preset (sanitized)',
            updatedAt: new Date().toISOString(),
            config,
          },
        });
        log('info', 'presets', `Preset "${name}" imported.`);
        return { name };
      },
      SetActive: (params) => {
        const name = asString(params.name);
        const presets = asRecord(get('settings.presets'));
        const preset = asRecord(presets[name]);
        if (!Object.keys(presets).includes(name)) throw new RpcError('not_found', `Preset "${name}" not found.`);
        set('settings.activePreset', name);
        const config = asRecord(preset.config);
        for (const section of ['gather', 'collect', 'tools', 'appearance', 'game', 'networking', 'discord', 'hotkeys']) {
          if (config[section] && typeof config[section] === 'object') {
            set(`settings.${section}`, cloneValue(config[section]));
          }
        }
        log('info', 'presets', `Preset "${name}" activated.`);
        return { activePreset: name };
      },
    },
    Planter: {
      GetState: () => get('planters'),
      AdjustPlanter: (params) => {
        const trackId = asString(params.trackId);
        const tracks = (get('planters.tracks') ?? []) as PlanterTrack[];
        const index = tracks.findIndex((track) => track.id === trackId);
        if (index < 0) throw new RpcError('not_found', `Planter track "${trackId}" not found.`);
        const updated: PlanterTrack = {
          ...tracks[index],
          ...(typeof params.field === 'string' ? { field: params.field } : {}),
          ...(typeof params.planter === 'string' ? { planter: params.planter } : {}),
          ...(typeof params.cycleMinutes === 'number' ? { cycleMinutes: params.cycleMinutes } : {}),
          ...(typeof params.lootIntervalMinutes === 'number' ? { lootIntervalMinutes: params.lootIntervalMinutes } : {}),
          ...(typeof params.status === 'string' ? { status: params.status as PlanterTrack['status'] } : {}),
        };
        const nextTracks = tracks.slice();
        nextTracks[index] = updated;
        set('planters.tracks', nextTracks);
        const horizon = asNumber(get('planters.horizonMinutes'), 240);
        set('planters.schedule', solvePlanterSchedule(nextTracks, horizon));
        log('info', 'planters', `Adjusted ${trackId}: ${fieldName(updated.field)} · ${updated.planter} · ${updated.cycleMinutes}m cycle.`);
        return updated;
      },
      RunAction: (params) => {
        const trackId = asString(params.trackId);
        const action = asString(params.action, 'plant');
        const tracks = (get('planters.tracks') ?? []) as PlanterTrack[];
        const index = tracks.findIndex((track) => track.id === trackId);
        if (index < 0) throw new RpcError('not_found', `Planter track "${trackId}" not found.`);
        const track = tracks[index];
        let updated: PlanterTrack = track;
        if (action === 'plant') {
          updated = { ...track, status: 'growing', remainingMinutes: track.cycleMinutes };
          log('info', 'planters', `Planted ${track.planter} on ${fieldName(track.field)} (${track.cycleMinutes}m cycle).`);
        } else if (action === 'harvest') {
          updated = { ...track, status: 'empty', remainingMinutes: 0 };
          log('success', 'planters', `Harvested ${track.planter} on ${fieldName(track.field)}.`);
        } else {
          updated = { ...track, status: 'empty', remainingMinutes: 0 };
          log('warn', 'planters', `Recalled planter from ${fieldName(track.field)}.`);
        }
        const nextTracks = tracks.slice();
        nextTracks[index] = updated;
        set('planters.tracks', nextTracks);
        set('planters.schedule', solvePlanterSchedule(nextTracks, asNumber(get('planters.horizonMinutes'), 240)));
        return updated;
      },
      PredictHorizon: (params) => {
        const horizon = Math.max(30, Math.min(720, asNumber(params.horizonMinutes, asNumber(get('planters.horizonMinutes'), 240))));
        set('planters.horizonMinutes', horizon);
        const schedule = solvePlanterSchedule((get('planters.tracks') ?? []) as PlanterTrack[], horizon);
        set('planters.schedule', schedule);
        log('info', 'planters', `Previewed ${horizon} min horizon (${schedule.filter((event) => event.kind === 'cycle').length} cycles).`);
        return schedule;
      },
      ResetCombo: (params) => {
        const comboId = asString(params.comboId, 'balanced');
        const list = Array.isArray(get('planters.lootCombos')) ? (get('planters.lootCombos') as Array<Record<string, unknown>>) : [];
        const combo = list.find((entry) => entry.id === comboId);
        if (!combo) throw new RpcError('not_found', `Loot combo "${comboId}" not found.`);
        set('planters.activeCombo', comboId);
        const fields = Array.isArray(combo.fields) ? (combo.fields as string[]) : [];
        const planters = Array.isArray(combo.planters) ? (combo.planters as string[]) : [];
        const tracks = (get('planters.tracks') ?? []) as PlanterTrack[];
        const nextTracks = tracks.map((track, index) => ({
          ...track,
          field: fields[index % Math.max(1, fields.length)] ?? track.field,
          planter: planters[index % Math.max(1, planters.length)] ?? track.planter,
          cycleMinutes: asNumber(combo.cycleMin, track.cycleMinutes),
          lootIntervalMinutes: asNumber(combo.lootIntervalMin, track.lootIntervalMinutes),
        }));
        set('planters.tracks', nextTracks);
        set('planters.schedule', solvePlanterSchedule(nextTracks, asNumber(get('planters.horizonMinutes'), 240)));
        log('info', 'planters', `Loot combo "${asString(combo.name, comboId)}" applied.`);
        return { comboId, tracks: nextTracks };
      },
    },
    ProfileStudio: {
      ListProfiles: () => PROFILE_KEYS.map((key) => ({ id: key, name: get(`settings.profiles['${key}'].name`) ?? key })),
      GetProfile: (params) => {
        const key = asString(params.id, asString(params.key, asString(get('state.studio.activeProfile'), DEFAULT_PROFILE_KEY)));
        return get(`settings.profiles['${key}']`) ?? null;
      },
      SaveProfile: (params) => {
        const key = asString(params.id, asString(params.key, asString(get('state.studio.activeProfile'), DEFAULT_PROFILE_KEY)));
        const profile = params.profile;
        if (profile && typeof profile === 'object') {
          set(`settings.profiles['${key}']`, cloneValue(profile));
        }
        log('info', 'studio', `Profile "${key}" saved (content hash refreshed).`);
        return get(`settings.profiles['${key}']`);
      },
      ImportProfile: (params) => {
        const profile = asRecord(params.profile);
        const key = asString(profile.id, asString(profile.name, 'Imported Profile')).trim();
        if (!key) throw new RpcError('invalid_profile', 'Imported profile needs an id.');
        if (!profile.base_token_weights || typeof profile.base_token_weights !== 'object') {
          throw new RpcError('invalid_profile', 'Imported profile is missing base_token_weights.');
        }
        set(`settings.profiles['${key}']`, cloneValue(profile));
        log('info', 'studio', `Profile "${key}" imported.`);
        return { id: key };
      },
      SelectProfile: (params) => {
        const key = asString(params.id, asString(params.key, DEFAULT_PROFILE_KEY));
        if (!get(`settings.profiles['${key}']`)) throw new RpcError('not_found', `Profile "${key}" not found.`);
        set('state.studio.activeProfile', key);
        set('settings.gather.ai.profile', key);
        log('info', 'studio', `Profile "${key}" selected for gather.`);
        return { id: key };
      },
      ReloadProfile: (params) => {
        const key = asString(params.id, asString(get('state.studio.activeProfile'), DEFAULT_PROFILE_KEY));
        if (!(PROFILE_KEYS as readonly string[]).includes(key)) {
          throw new RpcError('not_found', `Built-in profile "${key}" not found.`);
        }
        const baseline = getBaselineProfile(key as ProfileKey);
        set(`settings.profiles['${key}']`, baseline);
        log('warn', 'studio', `Profile "${key}" reloaded from built-in baseline.`);
        return baseline;
      },
      ListRecordings: () => {
        const recordings = (get('pathtest.recordings') ?? []) as Recording[];
        return recordings.map((recording) => ({
          id: recording.id,
          name: recording.name,
          profile: recording.profile,
          field: recording.field,
          fps: recording.fps,
          tickCount: recording.tickCount,
          createdAt: recording.createdAt,
          notes: recording.notes,
        }));
      },
      StepRecording: (params) => {
        const recordingId = asString(params.recordingId, asString(get('state.studio.activeRecordingId'), 'rec-blue-sweep'));
        const tick = Math.max(0, Math.round(asNumber(params.tick, 0)));
        const recordings = (get('pathtest.recordings') ?? []) as Recording[];
        const recording = recordings.find((entry) => entry.id === recordingId);
        if (!recording) throw new RpcError('not_found', `Recording "${recordingId}" not found.`);
        const safeTick = Math.min(recording.ticks.length - 1, tick);
        return { recordingId, tick: safeTick, ...recording.ticks[safeTick] };
      },
    },
    System: {
      Doctor: () => ({
        ok: true,
        generatedAt: new Date().toISOString(),
        checks: [
          { name: 'Loopback bind', status: 'ok', detail: '127.0.0.1 only' },
          { name: 'IPC bearer token', status: 'ok', detail: '256-bit per-session token required' },
          { name: 'Dry-run default', status: asBoolean(get('settings.capture.dryRun'), true) ? 'ok' : 'warn', detail: asBoolean(get('settings.capture.dryRun'), true) ? 'enabled' : 'live input unlocked' },
          { name: 'Kill switch', status: 'ok', detail: asString(get('settings.hotkeys.killSwitch'), 'F8') },
          { name: 'Telemetry', status: 'ok', detail: 'off by default' },
          { name: 'Lua sandbox', status: 'ok', detail: 'budgets enforced' },
        ],
      }),
      BackendStatuses: () => [
        { backend: 'capture', name: 'Mock Capture', status: 'ready', detail: 'Synthetic 1280×720 frames at 30 fps' },
        { backend: 'input', name: 'Dry-Run Input', status: 'ready', detail: 'No OS events emitted while dry-run is on' },
        { backend: 'vision', name: 'Calibrated CV Detector', status: 'ready', detail: '67 token classes · smoothing 2 frames' },
        { backend: 'relay', name: 'Local Relay', status: asString(get('state.relay.status'), 'stopped'), detail: '127.0.0.1:39123 · ChaCha20-Poly1305' },
      ],
      ListWindows: () => [
        { id: 'win-roblox', title: 'Roblox', process: 'RobloxPlayerBeta.exe', size: '1280×720', bound: true, note: 'Preview window (not attached)' },
        { id: 'win-other', title: 'Desktop', process: 'explorer.exe', size: '1920×1080', bound: false },
      ],
      ProbeCapture: () => ({ ok: true, backend: asString(get('settings.capture.backend'), 'auto'), fps: asNumber(get('settings.capture.targetFps'), 30), latencyMs: 6 }),
      ExportDiagnostics: () => {
        const bundle = {
          schema: 'nectarpilot.diagnostics.v1',
          generatedAt: new Date().toISOString(),
          appVersion: '0.3.0',
          engine: get('state.engine'),
          settings: get('settings'),
          recentLogs: (get('state.logs') ?? []).slice(-40),
        };
        log('info', 'system', 'Diagnostics bundle exported with secrets redacted.');
        return redactedJsonPreview(bundle);
      },
      ResetSettings: () => {
        const fresh = createMockState().settings as Record<string, unknown>;
        const current = asRecord(get('settings'));
        const reset = {
          ...fresh,
          presets: current.presets,
          profiles: fresh.profiles,
          activePreset: current.activePreset,
        };
        set('settings', reset);
        log('warn', 'system', 'Settings reset to defaults (presets preserved).');
        return { ok: true };
      },
      GetLogs: () => get('state.logs') ?? [],
    },
    Theme: {
      GetTheme: () => asString(get('settings.appearance.theme'), 'dark'),
      SetTheme: (params) => {
        const theme = asString(params.theme, 'dark');
        set('settings.appearance.theme', theme);
        return { theme };
      },
      GetColorScheme: () => asString(get('settings.appearance.colorScheme'), 'amber'),
      SetColorScheme: (params) => {
        const scheme = asString(params.scheme, asString(params.colorScheme, 'amber'));
        set('settings.appearance.colorScheme', scheme);
        return { scheme };
      },
    },
    Dashboard: {
      Snapshot: () => ({
        engine: get('state.engine'),
        statistics: get('statistics.session'),
        nectar: get('planters.nectarCurrent'),
        planters: get('state.dashboard.planters'),
        bugs: get('state.dashboard.bugs'),
        dispensers: get('state.dashboard.dispensers'),
        quests: get('state.dashboard.quests'),
      }),
      AdjustTimer: (params) => {
        const kind = asString(params.kind, 'bugs');
        const id = asString(params.id);
        const deltaSec = asNumber(params.deltaSec, asNumber(params.seconds, 0));
        const listPath = `state.dashboard.${kind}`;
        const list = Array.isArray(get(listPath)) ? (get(listPath) as Array<Record<string, unknown>>) : [];
        const next = list.map((entry) =>
          entry.id === id ? { ...entry, remainingSec: Math.max(0, asNumber(entry.remainingSec, 0) + deltaSec) } : entry,
        );
        set(listPath, next);
        return next.find((entry) => entry.id === id) ?? null;
      },
      MarkTimer: (params) => {
        const kind = asString(params.kind, 'bugs');
        const id = asString(params.id);
        const listPath = `state.dashboard.${kind}`;
        const list = Array.isArray(get(listPath)) ? (get(listPath) as Array<Record<string, unknown>>) : [];
        const next = list.map((entry) =>
          entry.id === id ? { ...entry, remainingSec: 0, status: kind === 'planters' ? 'ready' : entry.status } : entry,
        );
        set(listPath, next);
        log('info', 'dashboard', `Timer marked ready: ${kind}/${id}.`);
        return next.find((entry) => entry.id === id) ?? null;
      },
      SetTimerEnabled: (params) => {
        const kind = asString(params.kind, 'bugs');
        const id = asString(params.id);
        const enabled = asBoolean(params.enabled, true);
        const listPath = `state.dashboard.${kind}`;
        const list = Array.isArray(get(listPath)) ? (get(listPath) as Array<Record<string, unknown>>) : [];
        const next = list.map((entry) => (entry.id === id ? { ...entry, enabled } : entry));
        set(listPath, next);
        return next.find((entry) => entry.id === id) ?? null;
      },
      SkipQuest: (params) => {
        const id = asString(params.id);
        const listPath = 'state.dashboard.quests';
        const list = Array.isArray(get(listPath)) ? (get(listPath) as Array<Record<string, unknown>>) : [];
        const next = list.map((entry) => (entry.id === id ? { ...entry, active: false, skipped: true } : entry));
        set(listPath, next);
        log('info', 'collect', `Quest skipped: ${id}.`);
        return next.find((entry) => entry.id === id) ?? null;
      },
    },
    Relay: {
      Status: () => get('state.relay'),
      StartLocal: () => {
        const relay = asRecord(get('state.relay'));
        set('state.relay', { ...relay, status: 'listening', bind: '127.0.0.1', aead: 'chacha20-poly1305' });
        log('info', 'relay', 'Local relay listening on 127.0.0.1:39123 (AEAD enabled).');
        return get('state.relay');
      },
      StopLocal: () => {
        const relay = asRecord(get('state.relay'));
        set('state.relay', { ...relay, status: 'stopped' });
        log('info', 'relay', 'Local relay stopped.');
        return get('state.relay');
      },
      Connect: () => {
        const relay = asRecord(get('state.relay'));
        set('state.relay', { ...relay, status: 'connected' });
        log('success', 'relay', 'Connected to relay squad channel.');
        return get('state.relay');
      },
      Disconnect: () => {
        const relay = asRecord(get('state.relay'));
        set('state.relay', { ...relay, status: 'stopped' });
        log('info', 'relay', 'Disconnected from relay channel.');
        return get('state.relay');
      },
      ApproveJoin: (params) => {
        const id = asString(params.id, asString(params.name));
        const pendingList = Array.isArray(get('state.relay.pending')) ? (get('state.relay.pending') as Array<Record<string, unknown>>) : [];
        const request = pendingList.find((entry) => entry.id === id || entry.name === id);
        if (!request) throw new RpcError('not_found', 'Join request not found.');
        const membersList = Array.isArray(get('state.relay.members')) ? (get('state.relay.members') as Array<Record<string, unknown>>) : [];
        const member = {
          id: `m-${uid('mem')}`,
          name: request.name,
          role: request.requestedRole ?? 'gatherer',
          hive: request.hive ?? 'blue',
          status: 'online',
          trusted: false,
          lastSeenSec: 0,
          preset: 'Default',
        };
        set('state.relay.members', [...membersList, member]);
        set('state.relay.pending', pendingList.filter((entry) => entry.id !== request.id));
        log('success', 'relay', `Approved join request from ${asString(request.name, id)}.`);
        return member;
      },
      DenyJoin: (params) => {
        const id = asString(params.id, asString(params.name));
        const pendingList = Array.isArray(get('state.relay.pending')) ? (get('state.relay.pending') as Array<Record<string, unknown>>) : [];
        set('state.relay.pending', pendingList.filter((entry) => entry.id !== id && entry.name !== id));
        log('warn', 'relay', `Denied join request ${id}.`);
        return { ok: true };
      },
      TrustIdentity: (params) => {
        const id = asString(params.id, asString(params.name));
        const pendingList = Array.isArray(get('state.relay.pending')) ? (get('state.relay.pending') as Array<Record<string, unknown>>) : [];
        const membersList = Array.isArray(get('state.relay.members')) ? (get('state.relay.members') as Array<Record<string, unknown>>) : [];
        const request = pendingList.find((entry) => entry.id === id || entry.name === id);
        if (request) {
          const member = {
            id: `m-${uid('mem')}`,
            name: request.name,
            role: request.requestedRole ?? 'gatherer',
            hive: request.hive ?? 'blue',
            status: 'online',
            trusted: true,
            lastSeenSec: 0,
            preset: 'Default',
          };
          set('state.relay.members', [...membersList, member]);
          set('state.relay.pending', pendingList.filter((entry) => entry.id !== request.id));
          log('success', 'relay', `Approved and trusted ${asString(request.name, id)}.`);
          return member;
        }
        const nextMembers = membersList.map((entry) => (entry.id === id || entry.name === id ? { ...entry, trusted: true } : entry));
        set('state.relay.members', nextMembers);
        log('info', 'relay', `Trusted identity ${id}.`);
        return nextMembers.find((entry) => entry.id === id || entry.name === id) ?? { ok: true };
      },
      BanIdentity: (params) => {
        const id = asString(params.id, asString(params.name));
        const membersList = Array.isArray(get('state.relay.members')) ? (get('state.relay.members') as Array<Record<string, unknown>>) : [];
        const pendingList = Array.isArray(get('state.relay.pending')) ? (get('state.relay.pending') as Array<Record<string, unknown>>) : [];
        const bansList = Array.isArray(get('state.relay.bans')) ? (get('state.relay.bans') as Array<Record<string, unknown>>) : [];
        const target = membersList.find((entry) => entry.id === id || entry.name === id) ?? pendingList.find((entry) => entry.id === id || entry.name === id);
        const name = asString(target?.name, id);
        set('state.relay.members', membersList.filter((entry) => entry.id !== id && entry.name !== id));
        set('state.relay.pending', pendingList.filter((entry) => entry.id !== id && entry.name !== id));
        set('state.relay.bans', [
          ...bansList,
          { id: uid('ban'), name, reason: asString(params.reason, 'Banned by host'), at: new Date().toISOString() },
        ]);
        log('warn', 'relay', `Banned identity ${name}.`);
        return { ok: true };
      },
      RotateCode: () => {
        const alphabet = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';
        const block = (): string =>
          Array.from({ length: 4 }, () => alphabet[Math.floor(Math.random() * alphabet.length)]).join('');
        const code = `NECTAR-${block()}-${block()}`;
        set('state.relay.code', code);
        set('state.relay.codeRotatedAt', new Date().toISOString());
        log('info', 'relay', 'Join code rotated; previous pairing code is now invalid.');
        return code;
      },
      SetPolicy: (params) => {
        const policy = asString(params.policy, asString(params.joinPolicy, 'approval'));
        set('state.relay.joinPolicy', policy);
        set('settings.networking.joinPolicy', policy);
        log('info', 'relay', `Join policy set to ${policy}.`);
        return { joinPolicy: policy };
      },
      ListRemoteRequests: () => get('state.remoteRequests') ?? [],
      ApproveRemote: (params) => {
        const id = asString(params.id);
        const requestedScope = asString(params.scope, asString(params.permission, ''));
        const requests = Array.isArray(get('state.remoteRequests')) ? (get('state.remoteRequests') as Array<Record<string, unknown>>) : [];
        const request = requests.find((entry) => entry.id === id);
        if (!request) throw new RpcError('not_found', 'Remote request not found.');
        if (!asBoolean(get('settings.networking.remoteEnabled'), false)) {
          throw new RpcError('remote_disabled', 'Remote control is disabled. Enable it first (opt-in).');
        }
        if (!asBoolean(get('settings.networking.requireSessionApproval'), true)) {
          set('settings.networking.requireSessionApproval', true);
        }
        const permission = requestedScope === 'control' || requestedScope === 'view' ? requestedScope : asString(request.scope, 'view');
        const guest = asString(request.guest, 'Guest');
        set('state.remoteRequests', requests.filter((entry) => entry.id !== id));
        set('state.remote_session', {
          active: true,
          permission,
          guest,
          since: new Date().toISOString(),
        });
        audit('approved', `${guest} granted ${permission} scope from ${asString(request.ip, '127.0.0.1')}.`);
        log('warn', 'remote', `Remote ${permission} session approved for ${guest}.`);
        return get('state.remote_session');
      },
      DenyRemote: (params) => {
        const id = asString(params.id);
        const requests = Array.isArray(get('state.remoteRequests')) ? (get('state.remoteRequests') as Array<Record<string, unknown>>) : [];
        const request = requests.find((entry) => entry.id === id);
        set('state.remoteRequests', requests.filter((entry) => entry.id !== id));
        audit('denied', `Denied remote request from ${asString(request?.guest, id)}.`);
        log('info', 'remote', `Denied remote request ${id}.`);
        return { ok: true };
      },
      EndRemoteSession: () => {
        const session = asRecord(get('state.remote_session'));
        if (session.active) {
          audit('ended', `Ended remote session for ${asString(session.guest, 'guest')}.`);
          log('info', 'remote', `Ended remote session for ${asString(session.guest, 'guest')}.`);
        }
        set('state.remote_session', { active: false, permission: null, guest: '', since: null });
        return { active: false };
      },
    },
    Statistics: {
      GetSession: () => get('statistics.session'),
      GetHourly: () => get('statistics.hourly') ?? [],
      GetHistory: () => get('statistics.history') ?? [],
    },
  };

  return (namespace: string, method: string, params?: RpcParams): Promise<unknown> => {
    const group = handlers[namespace];
    if (!group) {
      return Promise.reject(new RpcError('unknown_namespace', `Unknown RPC namespace: ${namespace}`));
    }
    const handler = group[method];
    if (!handler) {
      return Promise.reject(new RpcError('unknown_method', `Unknown RPC method: ${namespace}.${method}`));
    }
    try {
      return Promise.resolve(handler(asRecord(params)));
    } catch (error) {
      return Promise.reject(error);
    }
  };
}

export { RpcError };
