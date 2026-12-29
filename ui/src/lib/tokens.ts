// 67-class token and field-object taxonomy for the NectarPilot UI.
// Mirrors nectarpilot-core::tokens (stable snake_case ids + metadata) using
// clean-room metadata authored for NectarPilot.

export type TokenCategory =
  | 'standard'
  | 'buff'
  | 'mark'
  | 'blue'
  | 'red'
  | 'colorless'
  | 'field_effect'
  | 'special'
  | 'hazard'
  | 'objective';

export interface TokenClassMeta {
  /** Stable snake_case identifier used in profile weight maps. */
  readonly id: string;
  /** Human readable label. */
  readonly label: string;
  readonly category: TokenCategory;
  readonly highValue: boolean;
  readonly duped: boolean;
  /** Default on-screen lifespan in seconds (age-decay scoring). */
  readonly defaultLifespan: number;
}

export interface TokenCategoryMeta {
  readonly id: TokenCategory;
  readonly label: string;
  readonly hint: string;
}

export const TOKEN_CATEGORIES: readonly TokenCategoryMeta[] = [
  { id: 'standard', label: 'Standard', hint: 'Basic collectible resource tokens' },
  { id: 'buff', label: 'Buff', hint: 'Ability tokens that grant an active buff' },
  { id: 'mark', label: 'Mark', hint: 'Marks and crit-enabling tokens' },
  { id: 'blue', label: 'Blue', hint: 'Blue-hive flavoured field tokens' },
  { id: 'red', label: 'Red', hint: 'Red-hive flavoured field tokens' },
  { id: 'colorless', label: 'Colorless', hint: 'Colour-neutral consumables' },
  { id: 'field_effect', label: 'Field Effect', hint: 'Persistent field effects and scenery objects' },
  { id: 'special', label: 'Special', hint: 'Rare, duped, or event tokens' },
  { id: 'hazard', label: 'Hazard', hint: 'Objects to avoid or treat carefully' },
  { id: 'objective', label: 'Objective', hint: 'Event objectives and loot containers' },
];

type RawToken = [
  id: string,
  label: string,
  category: TokenCategory,
  highValue: 0 | 1,
  duped: 0 | 1,
  lifespan: number,
];

// Canonical order matches nectarpilot-core TokenClass::all() (length 67).
const RAW_TOKENS: readonly RawToken[] = [
  ['honey', 'Honey', 'standard', 0, 0, 12],
  ['pollen', 'Pollen', 'standard', 0, 0, 12],
  ['treat', 'Treat', 'standard', 0, 0, 12],
  ['royal_jelly', 'Royal Jelly', 'standard', 0, 0, 12],
  ['blueberry', 'Blueberry', 'standard', 0, 0, 12],
  ['strawberry', 'Strawberry', 'standard', 0, 0, 12],
  ['pineapple', 'Pineapple', 'standard', 0, 0, 12],
  ['sunflower_seed', 'Sunflower Seed', 'standard', 0, 0, 12],
  ['ticket', 'Ticket', 'standard', 0, 0, 12],
  ['gumdrop', 'Gumdrop', 'standard', 0, 0, 12],
  ['red_boost', 'Red Boost', 'buff', 0, 0, 10],
  ['blue_boost', 'Blue Boost', 'buff', 0, 0, 10],
  ['white_boost', 'White Boost', 'buff', 0, 0, 10],
  ['focus', 'Focus', 'buff', 0, 0, 10],
  ['melody', 'Melody', 'buff', 1, 0, 10],
  ['haste', 'Haste', 'buff', 0, 0, 10],
  ['rage', 'Rage', 'buff', 0, 0, 10],
  ['baby_love', 'Baby Love', 'buff', 0, 0, 10],
  ['bear_morph', 'Bear Morph', 'buff', 0, 0, 10],
  ['token_link', 'Token Link', 'buff', 0, 0, 10],
  ['inspire', 'Inspire', 'buff', 0, 0, 10],
  ['bomb', 'Bomb', 'buff', 0, 0, 8],
  ['bomb_plus', 'Bomb+', 'buff', 0, 0, 8],
  ['buzz_bomb', 'Buzz Bomb', 'buff', 0, 0, 8],
  ['blue_bomb', 'Blue Bomb', 'blue', 0, 0, 8],
  ['red_bomb', 'Red Bomb', 'red', 0, 0, 8],
  ['fuzzy_bomb', 'Fuzzy Bomb', 'buff', 0, 0, 8],
  ['fuzz_ball', 'Fuzz Ball', 'hazard', 0, 0, 6],
  ['precise_mark', 'Precise Mark', 'mark', 1, 0, 8],
  ['target_practice', 'Target Practice', 'mark', 1, 0, 8],
  ['super_crit', 'Super Crit', 'mark', 1, 0, 8],
  ['honey_mark', 'Honey Mark', 'mark', 1, 0, 8],
  ['pollen_mark', 'Pollen Mark', 'mark', 1, 0, 8],
  ['festive_mark', 'Festive Mark', 'mark', 1, 0, 8],
  ['flame', 'Flame', 'field_effect', 1, 0, 10],
  ['dark_flame', 'Dark Flame', 'field_effect', 1, 0, 10],
  ['flame_fuel', 'Flame Fuel', 'field_effect', 0, 0, 10],
  ['bubble', 'Bubble', 'blue', 0, 0, 10],
  ['golden_bubble', 'Golden Bubble', 'blue', 1, 0, 10],
  ['pop_star', 'Pop Star', 'blue', 1, 0, 10],
  ['tide_surge', 'Tide Surge', 'blue', 1, 0, 10],
  ['guiding_star', 'Guiding Star', 'blue', 1, 0, 10],
  ['star_shower', 'Star Shower', 'red', 1, 0, 10],
  ['scorching_star', 'Scorching Star', 'red', 1, 0, 10],
  ['gummy_star', 'Gummy Star', 'colorless', 1, 0, 10],
  ['balloon', 'Balloon', 'objective', 0, 0, 20],
  ['golden_balloon', 'Golden Balloon', 'objective', 1, 0, 20],
  ['surprise_party', 'Surprise Party', 'special', 1, 0, 12],
  ['duped_token', 'Duped Token', 'special', 1, 1, 8],
  ['rare_token', 'Rare Token', 'special', 1, 0, 10],
  ['gifted_egg', 'Gifted Egg', 'objective', 1, 0, 30],
  ['egg', 'Egg', 'objective', 0, 0, 30],
  ['glitter', 'Glitter', 'colorless', 0, 0, 15],
  ['dice', 'Dice', 'colorless', 0, 0, 15],
  ['micro_converter', 'Micro Converter', 'colorless', 0, 0, 15],
  ['oil', 'Oil', 'colorless', 0, 0, 15],
  ['enzymes', 'Enzymes', 'colorless', 0, 0, 15],
  ['tropical_drink', 'Tropical Drink', 'colorless', 0, 0, 15],
  ['tornado', 'Tornado', 'field_effect', 0, 0, 15],
  ['impale', 'Impale', 'red', 1, 0, 8],
  ['vicious_spike', 'Vicious Spike', 'hazard', 0, 0, 8],
  ['sprinkler', 'Sprinkler', 'field_effect', 0, 0, 30],
  ['bloom', 'Bloom', 'field_effect', 1, 0, 20],
  ['loot_drop', 'Loot Drop', 'objective', 1, 0, 15],
  ['pollen_haze', 'Pollen Haze', 'field_effect', 0, 0, 15],
  ['coconuts', 'Coconuts', 'field_effect', 0, 0, 15],
  ['firefly', 'Firefly', 'field_effect', 0, 0, 15],
];

export const TOKEN_CLASSES: readonly TokenClassMeta[] = RAW_TOKENS.map(
  ([id, label, category, highValue, duped, defaultLifespan]) => ({
    id,
    label,
    category,
    highValue: highValue === 1,
    duped: duped === 1,
    defaultLifespan,
  }),
);

export const TOKEN_CLASS_COUNT = TOKEN_CLASSES.length;

const BY_ID: ReadonlyMap<string, TokenClassMeta> = new Map(
  TOKEN_CLASSES.map((meta) => [meta.id, meta]),
);

const normalizeId = (raw: string): string => raw.replace(/[^a-zA-Z0-9]/g, '').toLowerCase();

const BY_NORMALIZED_ID: ReadonlyMap<string, TokenClassMeta> = new Map(
  TOKEN_CLASSES.map((meta) => [normalizeId(meta.id), meta]),
);

/** Tolerant lookup accepting `precise_mark`, `PreciseMark`, `Precise Mark`, etc. */
export function getTokenClass(raw: string): TokenClassMeta | undefined {
  const direct = BY_ID.get(raw);
  if (direct) return direct;
  const needle = normalizeId(raw);
  if (!needle) return undefined;
  return BY_NORMALIZED_ID.get(needle);
}

export function tokensInCategory(category: TokenCategory | 'all'): readonly TokenClassMeta[] {
  if (category === 'all') return TOKEN_CLASSES;
  return TOKEN_CLASSES.filter((meta) => meta.category === category);
}

export function tokenCategoryLabel(category: TokenCategory): string {
  return TOKEN_CATEGORIES.find((entry) => entry.id === category)?.label ?? category;
}

/** Default uniform-ish weight map containing all 67 canonical token ids. */
export function defaultWeights(base = 1): Record<string, number> {
  const weights: Record<string, number> = {};
  for (const meta of TOKEN_CLASSES) {
    weights[meta.id] = meta.category === 'hazard' || meta.duped ? (meta.duped ? base * 3 : 0) : base;
  }
  return weights;
}
