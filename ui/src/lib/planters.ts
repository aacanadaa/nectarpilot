// Clean-room Planter Studio domain data and deterministic timeline solver.

export type NectarId = 'comforting' | 'motivating' | 'refreshing' | 'satisfying' | 'invigorating';

export interface NectarMeta {
  id: NectarId;
  label: string;
  color: string;
  description: string;
}

export const NECTAR_TYPES: readonly NectarMeta[] = [
  { id: 'comforting', label: 'Comforting', color: '#ff9f6b', description: 'Planter growth and honey conversion' },
  { id: 'motivating', label: 'Motivating', color: '#ffc857', description: 'Bee movement speed and gather pace' },
  { id: 'refreshing', label: 'Refreshing', color: '#5ec8f2', description: 'Energy and pollen refresh' },
  { id: 'satisfying', label: 'Satisfying', color: '#7ed88f', description: 'Honey from tokens and loot' },
  { id: 'invigorating', label: 'Invigorating', color: '#b58cff', description: 'Attack and ability uptime' },
];

export const NECTAR_IDS: readonly NectarId[] = NECTAR_TYPES.map((n) => n.id);

export interface FieldMeta {
  id: string;
  name: string;
  color: string;
  tier: 1 | 2 | 3;
}

/** 15 clean-room fields used across Gather, Planters, and redirects. */
export const FIELDS: readonly FieldMeta[] = [
  { id: 'sunflower', name: 'Sunflower', color: '#ffd24a', tier: 1 },
  { id: 'dandelion', name: 'Dandelion', color: '#f4e07a', tier: 1 },
  { id: 'mushroom', name: 'Mushroom', color: '#d98b6a', tier: 1 },
  { id: 'blue_flower', name: 'Blue Flower', color: '#5ea9ff', tier: 1 },
  { id: 'clover', name: 'Clover', color: '#58c98a', tier: 2 },
  { id: 'strawberry', name: 'Strawberry', color: '#ff7d7d', tier: 2 },
  { id: 'spider', name: 'Spider', color: '#b7a6ff', tier: 2 },
  { id: 'bamboo', name: 'Bamboo', color: '#8fd36b', tier: 2 },
  { id: 'pineapple', name: 'Pineapple', color: '#ffc04d', tier: 2 },
  { id: 'cactus', name: 'Cactus', color: '#79c98f', tier: 3 },
  { id: 'pumpkin', name: 'Pumpkin', color: '#ff9b52', tier: 3 },
  { id: 'rose', name: 'Rose', color: '#ff6f9c', tier: 3 },
  { id: 'pine_tree', name: 'Pine Tree', color: '#4fb38a', tier: 3 },
  { id: 'coconut', name: 'Coconut', color: '#c9a678', tier: 3 },
  { id: 'pepper', name: 'Pepper', color: '#ff5d5d', tier: 3 },
];

export const FIELD_IDS: readonly string[] = FIELDS.map((f) => f.id);

export function fieldById(id: string): FieldMeta | undefined {
  return FIELDS.find((field) => field.id === id);
}

export function fieldName(id: string): string {
  return fieldById(id)?.name ?? id;
}

export interface PlanterMeta {
  id: string;
  label: string;
  color: string;
  note: string;
}

export const PLANTERS: readonly PlanterMeta[] = [
  { id: 'clay', label: 'Clay', color: '#c98b64', note: 'Short, reliable cycles' },
  { id: 'candy', label: 'Candy', color: '#ff8fc7', note: 'Sweet loot bonus' },
  { id: 'hydro', label: 'Hydro', color: '#5ec8f2', note: 'Long nectar cycles' },
  { id: 'paper', label: 'Paper', color: '#e6dcc3', note: 'Fast eco turnaround' },
  { id: 'plastic', label: 'Plastic', color: '#f2c14e', note: 'Balanced loot yield' },
  { id: 'petal', label: 'Petal', color: '#ff9f6b', note: 'High nectar affinity' },
];

export const PLANTER_IDS: readonly string[] = PLANTERS.map((p) => p.id);

export function planterById(id: string): PlanterMeta | undefined {
  return PLANTERS.find((planter) => planter.id === id);
}

export type TrackStatus = 'growing' | 'ready' | 'harvesting' | 'empty';

export interface PlanterTrack {
  id: string;
  field: string;
  planter: string;
  cycleMinutes: number;
  lootIntervalMinutes: number;
  status: TrackStatus;
  remainingMinutes: number;
}

export interface LootCombo {
  id: string;
  name: string;
  description: string;
  fields: string[];
  planters: string[];
  lootIntervalMin: number;
  cycleMin: number;
}

export const LOOT_COMBOS: readonly LootCombo[] = [
  {
    id: 'balanced',
    name: 'Balanced Nectar',
    description: 'Mixed planters across five fields with a 45 min loot window.',
    fields: ['sunflower', 'clover', 'pine_tree', 'blue_flower', 'pepper'],
    planters: ['clay', 'candy', 'hydro', 'paper', 'plastic'],
    lootIntervalMin: 45,
    cycleMin: 90,
  },
  {
    id: 'loot_rush',
    name: 'Loot Rush',
    description: 'Frequent loot checks on short-cycle planters for event drops.',
    fields: ['clover', 'strawberry', 'cactus', 'rose'],
    planters: ['paper', 'candy', 'plastic', 'petal'],
    lootIntervalMin: 30,
    cycleMin: 60,
  },
  {
    id: 'coconut_cycle',
    name: 'Coconut Cycle',
    description: 'Long hydro cycles on the three tier-3 fields.',
    fields: ['coconut', 'pine_tree', 'pepper'],
    planters: ['hydro', 'hydro', 'hydro'],
    lootIntervalMin: 60,
    cycleMin: 120,
  },
  {
    id: 'eco',
    name: 'Idle Eco',
    description: 'Low-maintenance paper and clay planters with generous harvest windows.',
    fields: ['dandelion', 'mushroom', 'blue_flower'],
    planters: ['paper', 'clay', 'paper'],
    lootIntervalMin: 45,
    cycleMin: 75,
  },
];

export interface PlanterScheduleEvent {
  id: string;
  trackId: string;
  field: string;
  planter: string;
  startMin: number;
  endMin: number;
  kind: 'cycle' | 'loot';
  label: string;
}

export function defaultPlanterTracks(): PlanterTrack[] {
  return [
    { id: 'track-clay', field: 'sunflower', planter: 'clay', cycleMinutes: 60, lootIntervalMinutes: 45, status: 'growing', remainingMinutes: 18.5 },
    { id: 'track-candy', field: 'clover', planter: 'candy', cycleMinutes: 90, lootIntervalMinutes: 45, status: 'ready', remainingMinutes: 0 },
    { id: 'track-hydro', field: 'pine_tree', planter: 'hydro', cycleMinutes: 120, lootIntervalMinutes: 45, status: 'growing', remainingMinutes: 42 },
    { id: 'track-paper', field: 'blue_flower', planter: 'paper', cycleMinutes: 60, lootIntervalMinutes: 30, status: 'growing', remainingMinutes: 9.5 },
    { id: 'track-plastic', field: 'pepper', planter: 'plastic', cycleMinutes: 75, lootIntervalMinutes: 40, status: 'empty', remainingMinutes: 0 },
  ];
}

/** Deterministic field × planter affinity scores (0..100) for the matrix. */
export function buildPlanterMatrix(): Record<string, { planter: string; scores: Record<string, number> }> {
  const matrix: Record<string, { planter: string; scores: Record<string, number> }> = {};
  FIELDS.forEach((field, fieldIndex) => {
    const scores: Record<string, number> = {};
    PLANTERS.forEach((planter, planterIndex) => {
      const base = 42 + ((fieldIndex * 17 + planterIndex * 29 + field.tier * 11) % 41);
      const tierBonus = planterIndex === (field.tier + fieldIndex) % PLANTERS.length ? 12 : 0;
      scores[planter.id] = Math.min(100, base + tierBonus);
    });
    let best = PLANTERS[0].id;
    for (const planter of PLANTERS) {
      if (scores[planter.id] > scores[best]) best = planter.id;
    }
    matrix[field.id] = { planter: best, scores };
  });
  return matrix;
}

/**
 * Deterministic planter schedule preview. Each track yields consecutive cycle
 * bars across the horizon plus periodic loot markers inside each cycle.
 */
export function solvePlanterSchedule(
  tracks: readonly PlanterTrack[],
  horizonMinutes: number,
): PlanterScheduleEvent[] {
  const horizon = Math.max(15, Math.round(horizonMinutes));
  const events: PlanterScheduleEvent[] = [];
  tracks.forEach((track) => {
    if (track.status === 'empty') return;
    const cycle = Math.max(15, track.cycleMinutes);
    const lootEvery = Math.max(10, Math.min(cycle, track.lootIntervalMinutes));
    let start = track.status === 'growing' ? Math.max(0, cycle - track.remainingMinutes) : 0;
    if (track.status === 'growing') start = Math.round(start / 5) * 5;
    let cycleIndex = 0;
    while (start < horizon && cycleIndex < 12) {
      const end = Math.min(horizon, start + cycle);
      if (end - start >= 5) {
        events.push({
          id: `${track.id}-cycle-${cycleIndex}`,
          trackId: track.id,
          field: track.field,
          planter: track.planter,
          startMin: start,
          endMin: end,
          kind: 'cycle',
          label: `${fieldName(track.field)} · ${planterById(track.planter)?.label ?? track.planter}`,
        });
        let lootAt = start + lootEvery;
        let lootIndex = 0;
        while (lootAt < end - 0.5) {
          events.push({
            id: `${track.id}-loot-${cycleIndex}-${lootIndex}`,
            trackId: track.id,
            field: track.field,
            planter: track.planter,
            startMin: lootAt,
            endMin: lootAt,
            kind: 'loot',
            label: `Loot check · ${fieldName(track.field)}`,
          });
          lootAt += lootEvery;
          lootIndex += 1;
        }
      }
      start = end;
      cycleIndex += 1;
    }
  });
  return events.sort((a, b) => a.startMin - b.startMin || a.trackId.localeCompare(b.trackId));
}

export function defaultNectarTargets(): Record<NectarId, number> {
  return { comforting: 60, motivating: 75, refreshing: 45, satisfying: 80, invigorating: 35 };
}

export function defaultNectarCurrent(): Record<NectarId, number> {
  return { comforting: 42, motivating: 67, refreshing: 18, satisfying: 85, invigorating: 55 };
}
