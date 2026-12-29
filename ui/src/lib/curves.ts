// Deterministic curve evaluation mirroring nectarpilot-core::curves.
// Curves are pure data (JSON friendly) and evaluation always returns a finite
// number, even for NaN/Infinity inputs or inverted clamp bounds.

export type CurveKind = 'linear' | 'exponential' | 'piecewise';

export interface LinearCurve {
  kind: 'linear';
  slope: number;
  intercept: number;
  clamp_min?: number | null;
  clamp_max?: number | null;
}

export interface ExponentialCurve {
  kind: 'exponential';
  base: number;
  rate: number;
  offset: number;
  clamp_min?: number | null;
  clamp_max?: number | null;
}

export interface PiecewiseCurve {
  kind: 'piecewise';
  knots: [number, number][];
}

export type Curve = LinearCurve | ExponentialCurve | PiecewiseCurve;

function finiteOr(value: number, fallback: number): number {
  return Number.isFinite(value) ? value : fallback;
}

function optionalFinite(value: number | null | undefined): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined;
}

function clampToBounds(
  value: number,
  clampMin: number | null | undefined,
  clampMax: number | null | undefined,
): number {
  if (Number.isNaN(value)) {
    const lower = optionalFinite(clampMin) ?? 0;
    const upper = optionalFinite(clampMax) ?? lower;
    return Math.min(lower, upper);
  }
  let lo = -Number.MAX_VALUE;
  let hi = Number.MAX_VALUE;
  const min = optionalFinite(clampMin);
  const max = optionalFinite(clampMax);
  if (min !== undefined) lo = Math.max(lo, min);
  if (max !== undefined) hi = Math.min(hi, max);
  if (lo > hi) hi = lo;
  if (value === Infinity) return hi;
  if (value === -Infinity) return lo;
  if (value > hi) return hi;
  if (value < lo) return lo;
  return value;
}

function finiteUnit(value: number): number {
  if (Number.isFinite(value)) {
    return Math.min(Number.MAX_VALUE, Math.max(-Number.MAX_VALUE, value));
  }
  if (value === Infinity) return Number.MAX_VALUE;
  return -Number.MAX_VALUE;
}

/** Evaluate a curve at `x`. Always returns a finite number. */
export function evaluateCurve(curve: Curve, x: number): number {
  switch (curve.kind) {
    case 'linear': {
      const slope = finiteOr(curve.slope, 0);
      const intercept = finiteOr(curve.intercept, 0);
      const input = Number.isNaN(x) ? 0 : x;
      const raw = slope * input + intercept;
      return clampToBounds(raw, curve.clamp_min, curve.clamp_max);
    }
    case 'exponential': {
      const base = finiteOr(curve.base, 0);
      const rate = finiteOr(curve.rate, 0);
      const offset = finiteOr(curve.offset, 0);
      let exponent: number;
      if (Number.isNaN(x)) {
        exponent = 0;
      } else if (!Number.isFinite(x)) {
        if (rate === 0) {
          exponent = 0;
        } else if (x === Infinity) {
          exponent = rate > 0 ? 80 : -80;
        } else {
          exponent = rate > 0 ? -80 : 80;
        }
      } else {
        exponent = Math.max(-80, Math.min(80, rate * x));
      }
      const raw = base * Math.exp(exponent) + offset;
      return clampToBounds(raw, curve.clamp_min, curve.clamp_max);
    }
    case 'piecewise': {
      const sorted = curve.knots
        .filter(([kx, ky]) => Number.isFinite(kx) && Number.isFinite(ky))
        .map(([kx, ky]) => [kx, ky] as [number, number])
        .sort((a, b) => a[0] - b[0]);
      if (sorted.length === 0) return 0;
      const input = Number.isNaN(x) ? 0 : x;
      const first = sorted[0];
      if (input <= first[0]) return finiteUnit(first[1]);
      const last = sorted[sorted.length - 1];
      if (input >= last[0]) return finiteUnit(last[1]);
      for (let i = 0; i < sorted.length - 1; i += 1) {
        const [x0, y0] = sorted[i];
        const [x1, y1] = sorted[i + 1];
        if (input >= x0 && input <= x1) {
          const span = x1 - x0;
          if (Math.abs(span) <= Number.EPSILON) return finiteUnit(y1);
          const t = (input - x0) / span;
          const value = y0 + (y1 - y0) * t;
          return Number.isFinite(value) ? value : finiteUnit(y1);
        }
      }
      return finiteUnit(last[1]);
    }
    default:
      return 0;
  }
}

/** Returns an error message when the curve is structurally invalid, else null. */
export function validateCurve(curve: Curve): string | null {
  const checkClamps = (min?: number | null, max?: number | null): string | null => {
    if (min !== null && min !== undefined && !Number.isFinite(min)) {
      return 'clamp_min must be finite';
    }
    if (max !== null && max !== undefined && !Number.isFinite(max)) {
      return 'clamp_max must be finite';
    }
    if (min !== null && min !== undefined && max !== null && max !== undefined && min > max) {
      return `clamp_min (${min}) must be <= clamp_max (${max})`;
    }
    return null;
  };
  switch (curve.kind) {
    case 'linear':
      if (!Number.isFinite(curve.slope)) return 'slope must be finite';
      if (!Number.isFinite(curve.intercept)) return 'intercept must be finite';
      return checkClamps(curve.clamp_min, curve.clamp_max);
    case 'exponential':
      if (!Number.isFinite(curve.base)) return 'base must be finite';
      if (!Number.isFinite(curve.rate)) return 'rate must be finite';
      if (!Number.isFinite(curve.offset)) return 'offset must be finite';
      return checkClamps(curve.clamp_min, curve.clamp_max);
    case 'piecewise': {
      if (curve.knots.length === 0) return 'piecewise curve must contain at least one knot';
      let previous: number | undefined;
      for (let i = 0; i < curve.knots.length; i += 1) {
        const [kx, ky] = curve.knots[i];
        if (!Number.isFinite(kx) || !Number.isFinite(ky)) return `knot ${i} must be finite`;
        if (previous !== undefined && kx < previous) {
          return `knots must be sorted ascending (knot ${i})`;
        }
        previous = kx;
      }
      return null;
    }
    default:
      return 'unknown curve kind';
  }
}

/** Sample the curve with a clip to the provided y-window (for drawing). */
export function sampleCurve(
  curve: Curve,
  xMin: number,
  xMax: number,
  samples: number,
): { x: number; y: number }[] {
  const count = Math.max(2, Math.floor(samples));
  const points: { x: number; y: number }[] = [];
  for (let i = 0; i < count; i += 1) {
    const x = xMin + ((xMax - xMin) * i) / (count - 1);
    points.push({ x, y: evaluateCurve(curve, x) });
  }
  return points;
}

export function curveKindLabel(kind: CurveKind): string {
  switch (kind) {
    case 'linear':
      return 'Linear';
    case 'exponential':
      return 'Exponential';
    case 'piecewise':
      return 'Piecewise';
  }
}

export function curveFormula(curve: Curve): string {
  const clampSuffix = (min?: number | null, max?: number | null): string => {
    const parts: string[] = [];
    if (typeof min === 'number') parts.push(`min ${formatNum(min)}`);
    if (typeof max === 'number') parts.push(`max ${formatNum(max)}`);
    return parts.length ? `  [clamp ${parts.join(', ')}]` : '';
  };
  switch (curve.kind) {
    case 'linear':
      return `y = ${formatNum(curve.slope)}·x + ${formatNum(curve.intercept)}${clampSuffix(curve.clamp_min, curve.clamp_max)}`;
    case 'exponential':
      return `y = ${formatNum(curve.base)}·e^(${formatNum(curve.rate)}·x) + ${formatNum(curve.offset)}${clampSuffix(curve.clamp_min, curve.clamp_max)}`;
    case 'piecewise':
      return `piecewise · ${curve.knots.length} knot${curve.knots.length === 1 ? '' : 's'}`;
  }
}

function formatNum(value: number): string {
  if (!Number.isFinite(value)) return '—';
  if (Number.isInteger(value)) return String(value);
  return value.toFixed(3).replace(/0+$/, '').replace(/\.$/, '');
}

export function cloneCurve(curve: Curve): Curve {
  if (curve.kind === 'piecewise') {
    return { kind: 'piecewise', knots: curve.knots.map(([x, y]) => [x, y] as [number, number]) };
  }
  return { ...curve };
}
