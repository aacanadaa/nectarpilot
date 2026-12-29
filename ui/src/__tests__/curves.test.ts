import { describe, expect, it } from 'vitest';
import {
  cloneCurve,
  curveFormula,
  evaluateCurve,
  sampleCurve,
  validateCurve,
  type Curve,
} from '../lib/curves';

describe('curve evaluation', () => {
  it('evaluates and clamps linear curves', () => {
    const linear: Curve = { kind: 'linear', slope: 2, intercept: 1 };
    expect(evaluateCurve(linear, 3)).toBeCloseTo(7, 6);
    expect(validateCurve(linear)).toBeNull();

    const clamped: Curve = { kind: 'linear', slope: 2, intercept: 0, clamp_min: 0, clamp_max: 5 };
    expect(evaluateCurve(clamped, -10)).toBe(0);
    expect(evaluateCurve(clamped, 10)).toBe(5);
    expect(evaluateCurve(clamped, 2)).toBeCloseTo(4, 6);
  });

  it('evaluates exponential growth and clamped decay', () => {
    const growth: Curve = { kind: 'exponential', base: 1, rate: 0.5, offset: 0 };
    expect(evaluateCurve(growth, 0)).toBeCloseTo(1, 6);
    expect(evaluateCurve(growth, 2)).toBeCloseTo(Math.exp(1), 4);

    const decay: Curve = {
      kind: 'exponential',
      base: 1,
      rate: -0.25,
      offset: 0.1,
      clamp_min: 0.2,
      clamp_max: 1.1,
    };
    expect(evaluateCurve(decay, 0)).toBeCloseTo(1.1, 6);
    expect(evaluateCurve(decay, 10)).toBeCloseTo(0.2, 6);
    expect(Number.isFinite(evaluateCurve(decay, 1e30))).toBe(true);
    expect(Number.isFinite(evaluateCurve(decay, -1e30))).toBe(true);
  });

  it('interpolates piecewise knots, clamps ends, and handles unsorted knots', () => {
    const curve: Curve = {
      kind: 'piecewise',
      knots: [
        [0, 0],
        [1, 2],
        [3, 2],
      ],
    };
    expect(evaluateCurve(curve, -5)).toBe(0);
    expect(evaluateCurve(curve, 0.5)).toBeCloseTo(1, 6);
    expect(evaluateCurve(curve, 1.5)).toBeCloseTo(2, 6);
    expect(evaluateCurve(curve, 99)).toBe(2);

    const single: Curve = { kind: 'piecewise', knots: [[2, 7.5]] };
    expect(evaluateCurve(single, 0)).toBe(7.5);
    expect(evaluateCurve(single, 100)).toBe(7.5);

    const unsorted: Curve = {
      kind: 'piecewise',
      knots: [
        [3, 2],
        [0, 0],
        [1, 2],
      ],
    };
    expect(evaluateCurve(unsorted, 0.5)).toBeCloseTo(1, 6);
  });

  it('returns finite values for empty knots and NaN/Infinity inputs', () => {
    const empty: Curve = { kind: 'piecewise', knots: [] };
    expect(evaluateCurve(empty, 1)).toBe(0);
    expect(evaluateCurve(empty, Number.NaN)).toBe(0);
    expect(evaluateCurve(empty, Infinity)).toBe(0);
    expect(validateCurve(empty)).not.toBeNull();

    const curves: Curve[] = [
      { kind: 'linear', slope: 3, intercept: -2 },
      { kind: 'linear', slope: 1, intercept: 0, clamp_min: 0, clamp_max: 1 },
      { kind: 'exponential', base: 2, rate: 5, offset: 1 },
      { kind: 'exponential', base: 2, rate: -5, offset: 1, clamp_min: -1, clamp_max: 3 },
      { kind: 'piecewise', knots: [[0, 1], [10, 5]] },
    ];
    const inputs = [Number.NaN, Infinity, -Infinity, Number.MAX_VALUE, -Number.MAX_VALUE, 0, -1, 1, 1e20, -1e20];
    for (const curve of curves) {
      for (const input of inputs) {
        const output = evaluateCurve(curve, input);
        expect(Number.isFinite(output), `${JSON.stringify(curve)} @ ${input} -> ${output}`).toBe(true);
      }
    }
  });

  it('treats NaN slope/rate/base as zero-ish instead of propagating NaN', () => {
    const nanLinear: Curve = { kind: 'linear', slope: Number.NaN, intercept: Number.NaN };
    expect(evaluateCurve(nanLinear, 4)).toBe(0);
    const nanExp: Curve = { kind: 'exponential', base: Number.NaN, rate: 1, offset: 0 };
    expect(evaluateCurve(nanExp, 4)).toBe(0);
  });

  it('validates structural invariants', () => {
    expect(validateCurve({ kind: 'linear', slope: Number.NaN, intercept: 0 })).toMatch(/slope/);
    expect(validateCurve({ kind: 'linear', slope: 1, intercept: 0, clamp_min: 5, clamp_max: 1 })).toMatch(/clamp_min/);
    expect(
      validateCurve({ kind: 'exponential', base: 1, rate: Number.POSITIVE_INFINITY, offset: 0 }),
    ).toMatch(/rate/);
    expect(
      validateCurve({
        kind: 'piecewise',
        knots: [
          [1, 0],
          [0.5, 1],
        ],
      }),
    ).toMatch(/sorted/);
    expect(
      validateCurve({
        kind: 'piecewise',
        knots: [[0, Number.NaN]],
      }),
    ).toMatch(/finite/);
    expect(validateCurve({ kind: 'linear', slope: 1, intercept: 0 })).toBeNull();
  });

  it('samples curves and produces human-readable formulas', () => {
    const linear: Curve = { kind: 'linear', slope: 0.5, intercept: 1, clamp_min: 0, clamp_max: 5 };
    const points = sampleCurve(linear, 0, 10, 5);
    expect(points).toHaveLength(5);
    expect(points[0]).toEqual({ x: 0, y: 1 });
    expect(points[4]).toEqual({ x: 10, y: 5 });
    expect(curveFormula(linear)).toContain('y = 0.5·x + 1');
    expect(curveFormula({ kind: 'piecewise', knots: [[0, 0], [1, 1]] })).toContain('2 knots');
    expect(curveFormula({ kind: 'exponential', base: 1, rate: -0.1, offset: 0 })).toContain('e^');

    const cloned = cloneCurve({ kind: 'piecewise', knots: [[0, 0]] });
    expect(cloned).toEqual({ kind: 'piecewise', knots: [[0, 0]] });
    expect(cloned).not.toBe(linear);
  });
});
