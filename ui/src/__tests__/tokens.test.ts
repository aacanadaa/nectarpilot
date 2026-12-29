import { describe, expect, it } from 'vitest';
import {
  TOKEN_CATEGORIES,
  TOKEN_CLASSES,
  TOKEN_CLASS_COUNT,
  defaultWeights,
  getTokenClass,
  tokenCategoryLabel,
  tokensInCategory,
} from '../lib/tokens';

describe('67-class token taxonomy', () => {
  it('contains exactly 67 unique classes with snake_case ids and unique labels', () => {
    expect(TOKEN_CLASS_COUNT).toBe(67);
    expect(TOKEN_CLASSES).toHaveLength(67);
    const ids = new Set(TOKEN_CLASSES.map((meta) => meta.id));
    const labels = new Set(TOKEN_CLASSES.map((meta) => meta.label));
    expect(ids.size).toBe(67);
    expect(labels.size).toBe(67);
    for (const meta of TOKEN_CLASSES) {
      expect(meta.id).toMatch(/^[a-z0-9_]+$/);
      expect(meta.label.length).toBeGreaterThan(0);
      expect(Number.isFinite(meta.defaultLifespan)).toBe(true);
      expect(meta.defaultLifespan).toBeGreaterThan(0);
    }
  });

  it('populates all ten categories with readable labels', () => {
    expect(TOKEN_CATEGORIES).toHaveLength(10);
    expect(new Set(TOKEN_CATEGORIES.map((category) => category.id)).size).toBe(10);
    for (const category of TOKEN_CATEGORIES) {
      expect(tokensInCategory(category.id).length).toBeGreaterThan(0);
      expect(tokenCategoryLabel(category.id)).toBe(category.label);
    }
    expect(tokensInCategory('all')).toHaveLength(67);
  });

  it('marks only duped_token as duped and has high-value classes', () => {
    const duped = TOKEN_CLASSES.filter((meta) => meta.duped);
    expect(duped.map((meta) => meta.id)).toEqual(['duped_token']);
    expect(duped[0].highValue).toBe(true);
    expect(TOKEN_CLASSES.filter((meta) => meta.highValue).length).toBeGreaterThan(10);
    const hazards = TOKEN_CLASSES.filter((meta) => meta.category === 'hazard').map((meta) => meta.id);
    expect(hazards).toEqual(['fuzz_ball', 'vicious_spike']);
  });

  it('matches nectarpilot-core metadata for representative classes', () => {
    expect(getTokenClass('pop_star')).toMatchObject({
      id: 'pop_star',
      label: 'Pop Star',
      category: 'blue',
      highValue: true,
      duped: false,
      defaultLifespan: 10,
    });
    expect(getTokenClass('royal_jelly')).toMatchObject({ label: 'Royal Jelly', defaultLifespan: 12 });
    expect(getTokenClass('sprinkler')).toMatchObject({ category: 'field_effect', defaultLifespan: 30 });
    expect(getTokenClass('firefly')).toMatchObject({ id: 'firefly', label: 'Firefly' });
  });

  it('supports tolerant alias lookup and rejects unknown ids', () => {
    expect(getTokenClass('precise_mark')?.id).toBe('precise_mark');
    expect(getTokenClass('PreciseMark')?.id).toBe('precise_mark');
    expect(getTokenClass('precise-mark')?.id).toBe('precise_mark');
    expect(getTokenClass('Royal Jelly')?.id).toBe('royal_jelly');
    expect(getTokenClass('Golden Balloon')?.id).toBe('golden_balloon');
    expect(getTokenClass('not_a_token')).toBeUndefined();
    expect(getTokenClass('')).toBeUndefined();
  });

  it('builds a complete default weight map', () => {
    const weights = defaultWeights(1);
    expect(Object.keys(weights)).toHaveLength(67);
    for (const meta of TOKEN_CLASSES) {
      expect(typeof weights[meta.id]).toBe('number');
    }
    expect(weights.fuzz_ball).toBe(0);
    expect(weights.duped_token).toBe(3);
  });
});
