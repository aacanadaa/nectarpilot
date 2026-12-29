// Clean-room AI gather movement profiles for the NectarPilot UI.
// Five built-in hive profiles (Blue, Blue Eco, Red, Mixed, All Hives) with
// 67-class token weights, tuning curves, and action rules.

import type { Curve } from './curves';
import { TOKEN_CLASSES, defaultWeights } from './tokens';
import { cloneValue } from './store';

export type HiveColor = 'blue' | 'red' | 'mixed' | 'all';
export type ProfileMode = 'balanced' | 'eco' | 'ultra';

export interface ProfileActionRule {
  type: 'return_to_sprinkler' | 'execute_pattern' | 'prefer_class';
  label: string;
  detail?: string;
}

export interface ProfileTuning {
  hub_stud_radius: number;
  hub_wait_graph_clear_ms: number;
  idle_square_walk_edge_studs: number;
  interrupt_chase_max_distance: number;
  move_speed: number;
  cluster_radius: number;
  match_confidence: number;
  sprinkler_cooldown_secs: number;
}

export interface AiProfile {
  id: string;
  name: string;
  hive: HiveColor;
  mode: ProfileMode;
  notes: string;
  patterns: string[];
  action_rules: ProfileActionRule[];
  tuning: ProfileTuning;
  curves: Record<string, Curve>;
  base_token_weights: Record<string, number>;
}

export const PROFILE_KEYS = ['Blue', 'Blue Eco', 'Red', 'Mixed', 'All Hives'] as const;
export type ProfileKey = (typeof PROFILE_KEYS)[number];

export const DEFAULT_PROFILE_KEY: ProfileKey = 'Blue';

export const PROFILE_CURVE_GROUPS: { id: string; label: string; curves: string[] }[] = [
  {
    id: 'tuning',
    label: 'Tuning curves',
    curves: [
      'travel_penalty',
      'hub_reach_penalty',
      'first_seen_decay',
      'last_seen_decay',
      'urgency_curve',
      'cluster_curve',
      'movement_threshold_curve',
    ],
  },
  {
    id: 'buff',
    label: 'Buff curves',
    curves: [
      'pop_star',
      'tide_surge',
      'guiding_star',
      'blue_boost',
      'focus',
      'melody',
      'honey_made',
      'red_boost',
      'flame_heat',
      'impale_window',
    ],
  },
];

export const ALL_PROFILE_CURVES: string[] = PROFILE_CURVE_GROUPS.flatMap((group) => group.curves);

export const CURVE_LABELS: Record<string, string> = {
  travel_penalty: 'Travel penalty',
  hub_reach_penalty: 'Hub reach penalty',
  first_seen_decay: 'First-seen decay',
  last_seen_decay: 'Last-seen decay',
  urgency_curve: 'Urgency curve',
  cluster_curve: 'Cluster bonus curve',
  movement_threshold_curve: 'Movement threshold',
  pop_star: 'Pop Star buff',
  tide_surge: 'Tide Surge buff',
  guiding_star: 'Guiding Star buff',
  blue_boost: 'Blue Boost buff',
  focus: 'Focus buff',
  melody: 'Melody buff',
  honey_made: 'Honey Made buff',
  red_boost: 'Red Boost buff',
  flame_heat: 'Flame heat',
  impale_window: 'Impale window',
};

/** Encode a profile key for the path store: `settings.profiles['Blue Eco']`. */
export function profilePath(key: string, suffix?: string): string {
  const escaped = key.replace(/\\/g, '\\\\').replace(/'/g, "\\'");
  const base = `settings.profiles['${escaped}']`;
  return suffix ? `${base}.${suffix}` : base;
}

const COMMON_WEIGHTS: Record<string, number> = {
  honey: 1.6,
  pollen: 1.2,
  treat: 0.9,
  royal_jelly: 1.5,
  blueberry: 1.0,
  strawberry: 1.0,
  pineapple: 1.0,
  sunflower_seed: 1.0,
  ticket: 1.8,
  gumdrop: 1.1,
  white_boost: 1.8,
  focus: 2.0,
  melody: 2.6,
  haste: 2.0,
  rage: 2.0,
  baby_love: 1.9,
  bear_morph: 1.5,
  token_link: 2.4,
  inspire: 2.0,
  bomb: 2.2,
  bomb_plus: 2.6,
  buzz_bomb: 2.0,
  fuzzy_bomb: 2.0,
  fuzz_ball: 0,
  precise_mark: 4.0,
  target_practice: 3.6,
  super_crit: 3.8,
  honey_mark: 3.2,
  pollen_mark: 3.2,
  festive_mark: 3.0,
  flame: 2.8,
  dark_flame: 2.4,
  flame_fuel: 1.6,
  balloon: 1.6,
  golden_balloon: 2.8,
  surprise_party: 3.0,
  duped_token: 3.6,
  rare_token: 3.8,
  gifted_egg: 3.5,
  egg: 2.0,
  glitter: 1.7,
  dice: 1.7,
  micro_converter: 1.5,
  oil: 1.5,
  enzymes: 1.5,
  tropical_drink: 1.5,
  tornado: 1.4,
  vicious_spike: 0,
  sprinkler: 1.8,
  bloom: 2.6,
  loot_drop: 3.0,
  pollen_haze: 1.5,
  coconuts: 1.4,
  firefly: 1.4,
};

const BLUE_HIVE_WEIGHTS: Record<string, number> = {
  bubble: 2.16,
  golden_bubble: 3.78,
  pop_star: 4.32,
  tide_surge: 4.32,
  guiding_star: 4.05,
  blue_bomb: 2.43,
  blue_boost: 2.53,
  gummy_star: 2.8,
  impale: 0.84,
  red_bomb: 0.63,
  red_boost: 0.99,
  star_shower: 1.05,
  scorching_star: 1.12,
};

const RED_HIVE_WEIGHTS: Record<string, number> = {
  star_shower: 4.1,
  scorching_star: 4.4,
  impale: 3.8,
  red_bomb: 3.4,
  red_boost: 3.5,
  flame: 4.0,
  dark_flame: 3.8,
  flame_fuel: 2.2,
  gummy_star: 3.0,
  pop_star: 0.55,
  tide_surge: 0.5,
  guiding_star: 0.5,
  golden_bubble: 0.6,
  bubble: 0.6,
  blue_bomb: 0.5,
  blue_boost: 0.5,
  fuzz_ball: 0.25,
  vicious_spike: 0.1,
};

const MIXED_WEIGHTS: Record<string, number> = {
  pop_star: 3.4,
  tide_surge: 3.4,
  guiding_star: 3.2,
  golden_bubble: 3.0,
  bubble: 1.8,
  blue_bomb: 2.0,
  blue_boost: 2.1,
  star_shower: 3.4,
  scorching_star: 3.5,
  impale: 2.7,
  red_bomb: 2.0,
  red_boost: 2.1,
  flame: 2.8,
  dark_flame: 2.6,
  gummy_star: 2.6,
  precise_mark: 3.8,
  target_practice: 3.5,
  super_crit: 3.7,
};

function buildWeights(overrides: Record<string, number>, allHives = false): Record<string, number> {
  if (allHives) {
    const weights: Record<string, number> = {};
    for (const meta of TOKEN_CLASSES) {
      if (meta.category === 'hazard') weights[meta.id] = 0;
      else if (meta.duped) weights[meta.id] = 2.5;
      else if (meta.highValue) weights[meta.id] = 1.6;
      else weights[meta.id] = 1.0;
    }
    return weights;
  }
  const weights = defaultWeights(1);
  for (const meta of TOKEN_CLASSES) {
    if (Object.prototype.hasOwnProperty.call(COMMON_WEIGHTS, meta.id)) {
      weights[meta.id] = COMMON_WEIGHTS[meta.id];
    }
  }
  for (const meta of TOKEN_CLASSES) {
    if (Object.prototype.hasOwnProperty.call(overrides, meta.id)) {
      weights[meta.id] = overrides[meta.id];
    }
  }
  return weights;
}

function blueEcoWeights(): Record<string, number> {
  return {
    ...buildWeights(BLUE_HIVE_WEIGHTS),
    pop_star: 4.65,
    tide_surge: 4.55,
    guiding_star: 4.3,
    golden_bubble: 3.95,
    bubble: 2.0,
    blue_boost: 2.7,
    bloom: 3.1,
    flame: 1.3,
    dark_flame: 0.45,
    impale: 0.2,
    red_boost: 0.35,
    red_bomb: 0.3,
    star_shower: 0.4,
    scorching_star: 0.35,
    pollen: 1.45,
    honey: 1.5,
  };
}

function piecewise(knots: [number, number][]): Curve {
  return { kind: 'piecewise', knots };
}

function linear(slope: number, intercept: number, clamp_min?: number, clamp_max?: number): Curve {
  return {
    kind: 'linear',
    slope,
    intercept,
    ...(clamp_min !== undefined ? { clamp_min } : { clamp_min: null }),
    ...(clamp_max !== undefined ? { clamp_max } : { clamp_max: null }),
  };
}

function exponential(base: number, rate: number, offset: number, clamp_min?: number, clamp_max?: number): Curve {
  return {
    kind: 'exponential',
    base,
    rate,
    offset,
    ...(clamp_min !== undefined ? { clamp_min } : { clamp_min: null }),
    ...(clamp_max !== undefined ? { clamp_max } : { clamp_max: null }),
  };
}

function sampleBuffCurve(peak: number, late: number): Curve {
  return piecewise([
    [0, 0.8],
    [5, 1.0],
    [15, peak],
    [30, late],
  ]);
}

function buildCurves(profile: ProfileKey): Record<string, Curve> {
  const eco = profile === 'Blue Eco';
  const red = profile === 'Red';
  const mixed = profile === 'Mixed';
  const curves: Record<string, Curve> = {
    travel_penalty: linear(red ? 0.18 : eco ? 0.11 : 0.14, 0, 0, 0.85),
    hub_reach_penalty: linear(red ? 0.09 : 0.06, 0, 0, 0.8),
    first_seen_decay: exponential(1, eco ? -0.045 : -0.06, 0, 0.25, 1),
    last_seen_decay: exponential(1, red ? -0.16 : -0.2, 0, 0.15, 1),
    urgency_curve: piecewise(
      red
        ? [
            [0, 0],
            [0.25, 0.03],
            [0.5, 0.1],
            [0.8, 0.3],
            [1, 0.62],
          ]
        : [
            [0, 0],
            [0.25, 0.02],
            [0.5, 0.08],
            [0.8, 0.25],
            [1, 0.55],
          ],
    ),
    cluster_curve: piecewise([
      [0, 0],
      [1, 0],
      [2, 0.06],
      [4, 0.15],
      [8, 0.28],
      [16, 0.35],
    ]),
    movement_threshold_curve: linear(mixed ? 0.05 : 0, mixed ? 0.05 : 0),
    pop_star: sampleBuffCurve(1.2, 1.3),
    tide_surge: sampleBuffCurve(1.2, 1.3),
    guiding_star: sampleBuffCurve(1.18, 1.28),
    blue_boost: sampleBuffCurve(1.16, 1.18),
    focus: sampleBuffCurve(1.15, 1.15),
    melody: sampleBuffCurve(1.16, 1.2),
    honey_made: sampleBuffCurve(1.1, 1.1),
    red_boost: piecewise([
      [0, 0.75],
      [4, 1.0],
      [12, 1.22],
      [30, 1.3],
    ]),
    flame_heat: exponential(0.25, red ? 0.11 : 0.08, 0.2, 0.2, 1.05),
    impale_window: piecewise([
      [0, 0.6],
      [2, 1.0],
      [6, 1.15],
      [10, 0.7],
    ]),
  };
  return curves;
}

function buildTuning(profile: ProfileKey): ProfileTuning {
  const eco = profile === 'Blue Eco';
  const red = profile === 'Red';
  return {
    hub_stud_radius: eco ? 6.5 : red ? 7.5 : 8.0,
    hub_wait_graph_clear_ms: 1000,
    idle_square_walk_edge_studs: 24,
    interrupt_chase_max_distance: eco ? 16 : 20,
    move_speed: red ? 320 : 300,
    cluster_radius: 16,
    match_confidence: 0.5,
    sprinkler_cooldown_secs: 2,
  };
}

function buildProfile(profile: ProfileKey): AiProfile {
  const weights =
    profile === 'Blue'
      ? buildWeights(BLUE_HIVE_WEIGHTS)
      : profile === 'Blue Eco'
        ? blueEcoWeights()
        : profile === 'Red'
          ? buildWeights(RED_HIVE_WEIGHTS)
          : profile === 'Mixed'
            ? buildWeights(MIXED_WEIGHTS)
            : buildWeights({}, true);

  const commonRules: ProfileActionRule[] = [
    { type: 'return_to_sprinkler', label: 'Return to sprinkler', detail: 'Regroup at the nearest active sprinkler between bursts' },
    { type: 'execute_pattern', label: 'Execute pattern', detail: 'Run the active Lua gather pattern inside the chosen field' },
  ];
  const preferRules: ProfileActionRule[] =
    profile === 'Blue' || profile === 'Blue Eco'
      ? [
          { type: 'prefer_class', label: 'Prefer Pop Star', detail: '+1.5 weight bonus' },
          { type: 'prefer_class', label: 'Prefer Tide Surge', detail: '+1.5 weight bonus' },
          { type: 'prefer_class', label: 'Prefer Golden Bubble', detail: '+0.8 weight bonus' },
        ]
      : profile === 'Red'
        ? [
            { type: 'prefer_class', label: 'Prefer Scorching Star', detail: '+1.6 weight bonus' },
            { type: 'prefer_class', label: 'Prefer Impale', detail: '+1.2 weight bonus' },
            { type: 'prefer_class', label: 'Prefer Dark Flame', detail: '+0.9 weight bonus' },
          ]
        : profile === 'Mixed'
          ? [
              { type: 'prefer_class', label: 'Prefer Precise Mark', detail: '+1.1 weight bonus' },
              { type: 'prefer_class', label: 'Prefer Loot Drop', detail: '+0.8 weight bonus' },
            ]
          : [{ type: 'prefer_class', label: 'Prefer Bloom', detail: '+0.6 weight bonus' }];

  const meta: Record<ProfileKey, { name: string; hive: HiveColor; mode: ProfileMode; notes: string; patterns: string[] }> = {
    Blue: {
      name: 'Blue Gather (Default)',
      hive: 'blue',
      mode: 'balanced',
      notes: 'Balanced blue-hive gather focusing on bubbles, stars, and blue field tokens.',
      patterns: ['sprinkler_shift', 'field_sweep'],
    },
    'Blue Eco': {
      name: 'Blue Eco',
      hive: 'blue',
      mode: 'eco',
      notes: 'Conservative blue economy profile: longer token lifetimes, lower travel penalty, fewer flames.',
      patterns: ['sprinkler_shift'],
    },
    Red: {
      name: 'Red Gather',
      hive: 'red',
      mode: 'balanced',
      notes: 'Red-hive gather prioritising flames, scorching stars, impales, and precise marks.',
      patterns: ['sprinkler_shift', 'field_sweep'],
    },
    Mixed: {
      name: 'Mixed Hive',
      hive: 'mixed',
      mode: 'balanced',
      notes: 'Colour-neutral profile for mixed hives: values marks, loot drops, and both star families.',
      patterns: ['sprinkler_shift', 'field_sweep'],
    },
    'All Hives': {
      name: 'Gather (All Hives)',
      hive: 'all',
      mode: 'balanced',
      notes: 'Uniform baseline profile that works on every hive colour with high-value token bonuses.',
      patterns: ['field_sweep'],
    },
  };

  const info = meta[profile];
  return {
    id: profile,
    name: info.name,
    hive: info.hive,
    mode: info.mode,
    notes: info.notes,
    patterns: info.patterns,
    action_rules: [...commonRules, ...preferRules],
    tuning: buildTuning(profile),
    curves: buildCurves(profile),
    base_token_weights: weights,
  };
}

const BASELINES: Record<ProfileKey, AiProfile> = {
  Blue: buildProfile('Blue'),
  'Blue Eco': buildProfile('Blue Eco'),
  Red: buildProfile('Red'),
  Mixed: buildProfile('Mixed'),
  'All Hives': buildProfile('All Hives'),
};

export function getBaselineProfile(key: ProfileKey): AiProfile {
  return cloneValue(BASELINES[key]);
}

export function getBaselineWeight(key: ProfileKey, tokenId: string): number {
  return BASELINES[key].base_token_weights[tokenId] ?? 1;
}

/** Fresh mutable profiles map for the reactive store (`settings.profiles`). */
export function createInitialProfiles(): Record<ProfileKey, AiProfile> {
  return cloneValue(BASELINES);
}

export function getProfile(key: string): AiProfile | undefined {
  if ((PROFILE_KEYS as readonly string[]).includes(key)) {
    return BASELINES[key as ProfileKey];
  }
  return undefined;
}

export const HIVE_COLORS: { id: HiveColor; label: string }[] = [
  { id: 'blue', label: 'Blue' },
  { id: 'red', label: 'Red' },
  { id: 'mixed', label: 'Mixed' },
  { id: 'all', label: 'All Hives' },
];
