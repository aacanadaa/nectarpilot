import {
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from 'react';
import {
  cloneCurve,
  curveFormula,
  evaluateCurve,
  sampleCurve,
  validateCurve,
  type Curve,
  type CurveKind,
  type ExponentialCurve,
  type LinearCurve,
  type PiecewiseCurve,
} from '../lib/curves';
import { NumberInput, Select } from './controls';

const VIEW_W = 520;
const VIEW_H = 250;
const MARGIN = { left: 46, right: 18, top: 16, bottom: 32 };
const PLOT_W = VIEW_W - MARGIN.left - MARGIN.right;
const PLOT_H = VIEW_H - MARGIN.top - MARGIN.bottom;

export interface CurveEditorProps {
  curve: Curve;
  onChange: (curve: Curve) => void;
  xDomain?: [number, number];
  yDomain?: [number, number];
  compact?: boolean;
  className?: string;
}

const round3 = (value: number): number => Math.round(value * 1000) / 1000;
const clampNumber = (value: number, min: number, max: number): number =>
  Math.min(max, Math.max(min, value));

const KIND_OPTIONS = [
  { value: 'linear', label: 'Linear' },
  { value: 'exponential', label: 'Exponential' },
  { value: 'piecewise', label: 'Piecewise' },
];

type DragTarget =
  | { kind: 'knot'; index: number }
  | { kind: 'linear-left' }
  | { kind: 'linear-right' }
  | { kind: 'exp-left' }
  | { kind: 'exp-right' };

function OptionalNumberInput({
  value,
  onChange,
  ariaLabel,
}: {
  value: number | null | undefined;
  onChange: (value: number | null) => void;
  ariaLabel: string;
}) {
  const [text, setText] = useState(value === null || value === undefined ? '' : String(value));
  useEffect(() => {
    setText(value === null || value === undefined ? '' : String(value));
  }, [value]);
  return (
    <input
      type="number"
      className="np-input np-input-sm"
      step={0.05}
      value={text}
      aria-label={ariaLabel}
      placeholder="none"
      onChange={(event) => {
        const next = event.target.value;
        setText(next);
        if (next.trim() === '') {
          onChange(null);
          return;
        }
        const parsed = Number(next);
        if (Number.isFinite(parsed)) onChange(parsed);
      }}
      onBlur={() => {
        if (text.trim() === '') setText('');
      }}
    />
  );
}

function convertCurve(
  curve: Curve,
  nextKind: CurveKind,
  xMin: number,
  xMax: number,
  yMin: number,
  yMax: number,
): Curve {
  if (curve.kind === nextKind) return cloneCurve(curve);
  const xRange = Math.max(1e-6, xMax - xMin);

  if (nextKind === 'linear') {
    const y0 = clampNumber(evaluateCurve(curve, xMin), yMin, yMax);
    const y1 = clampNumber(evaluateCurve(curve, xMax), yMin, yMax);
    const slope = round3((y1 - y0) / xRange);
    const intercept = round3(y0 - slope * xMin);
    const clamps =
      curve.kind === 'piecewise'
        ? { clamp_min: round3(yMin), clamp_max: round3(yMax) }
        : { clamp_min: curve.clamp_min ?? null, clamp_max: curve.clamp_max ?? null };
    return { kind: 'linear', slope, intercept, ...clamps };
  }

  if (nextKind === 'exponential') {
    const startX = xMin <= 0 && xMax >= 0 ? 0 : xMin;
    const startY = clampNumber(evaluateCurve(curve, startX), yMin + 0.01, yMax);
    const endY = clampNumber(evaluateCurve(curve, xMax), yMin + 0.01, yMax);
    const base = round3(clampNumber(startY, 0.05, Math.max(0.1, yMax * 2)));
    const ratio = endY / Math.max(0.001, base);
    const rate = round3(clampNumber(Math.log(Math.max(0.01, ratio)) / Math.max(1, xRange), -2, 2));
    const clamps =
      curve.kind === 'piecewise'
        ? { clamp_min: round3(yMin), clamp_max: round3(yMax) }
        : { clamp_min: curve.clamp_min ?? null, clamp_max: curve.clamp_max ?? null };
    return { kind: 'exponential', base, rate, offset: 0, ...clamps };
  }

  // piecewise
  const knots: [number, number][] = [];
  const fractions = [0, 0.25, 0.5, 0.75, 1];
  for (const fraction of fractions) {
    const x = round3(xMin + xRange * fraction);
    const y = round3(clampNumber(evaluateCurve(curve, x), yMin, yMax));
    knots.push([x, y]);
  }
  return { kind: 'piecewise', knots };
}

export function CurveEditor({
  curve,
  onChange,
  xDomain = [0, 30],
  yDomain = [0, 1.6],
  compact = false,
  className,
}: CurveEditorProps) {
  const rawId = useId().replace(/:/g, '');
  const clipId = `np-curve-clip-${rawId}`;
  const svgRef = useRef<SVGSVGElement | null>(null);
  const dragRef = useRef<DragTarget | null>(null);
  const [activeKnot, setActiveKnot] = useState<number | null>(null);

  const [xMin, xMax] = xDomain[0] < xDomain[1] ? xDomain : [xDomain[1], xDomain[0]];
  const [yMin, yMax] = yDomain[0] < yDomain[1] ? yDomain : [yDomain[1], yDomain[0]];
  const xRange = xMax - xMin;
  const yRange = yMax - yMin;

  const mapX = (x: number): number => MARGIN.left + ((x - xMin) / xRange) * PLOT_W;
  const mapY = (y: number): number => MARGIN.top + (1 - (y - yMin) / yRange) * PLOT_H;
  const invX = (px: number): number => xMin + ((px - MARGIN.left) / PLOT_W) * xRange;
  const invY = (py: number): number => yMin + (1 - (py - MARGIN.top) / PLOT_H) * yRange;

  const samples = useMemo(() => sampleCurve(curve, xMin, xMax, 140), [curve, xMin, xMax]);
  const linePath = useMemo(() => {
    const limit = yRange * 3;
    return samples
      .map((point, index) => {
        const y = clampNumber(point.y, yMin - limit, yMax + limit);
        return `${index === 0 ? 'M' : 'L'} ${mapX(point.x).toFixed(2)} ${mapY(y).toFixed(2)}`;
      })
      .join(' ');
  }, [samples, yMin, yMax, yRange, xMin, xMax]);

  const areaPath = useMemo(() => {
    if (samples.length === 0) return '';
    const limit = yRange * 3;
    const first = samples[0];
    const last = samples[samples.length - 1];
    const baseY = mapY(yMin);
    const points = samples.map((point) => {
      const y = clampNumber(point.y, yMin - limit, yMax + limit);
      return `L ${mapX(point.x).toFixed(2)} ${mapY(y).toFixed(2)}`;
    });
    return `M ${mapX(first.x).toFixed(2)} ${baseY} ${points.join(' ')} L ${mapX(last.x).toFixed(2)} ${baseY} Z`;
  }, [samples, yMin, yMax, yRange]);

  const xTicks = useMemo(
    () => Array.from({ length: 7 }, (_, index) => xMin + (xRange * index) / 6),
    [xMin, xRange],
  );
  const yTicks = useMemo(
    () => Array.from({ length: 5 }, (_, index) => yMin + (yRange * index) / 4),
    [yMin, yRange],
  );

  const validationError = validateCurve(curve);

  const toData = (clientX: number, clientY: number): { x: number; y: number } | null => {
    const svg = svgRef.current;
    if (!svg) return null;
    const rect = svg.getBoundingClientRect();
    if (!rect.width || !rect.height) return null;
    const px = ((clientX - rect.left) / rect.width) * VIEW_W;
    const py = ((clientY - rect.top) / rect.height) * VIEW_H;
    return {
      x: clampNumber(invX(px), xMin, xMax),
      y: clampNumber(invY(py), yMin, yMax),
    };
  };

  const applyDrag = (target: DragTarget, point: { x: number; y: number }) => {
    if (target.kind === 'knot' && curve.kind === 'piecewise') {
      const knots = curve.knots.map(([x, y]) => [x, y] as [number, number]);
      const index = target.index;
      if (index < 0 || index >= knots.length) return;
      const gap = xRange * 0.015;
      const lower = index > 0 ? knots[index - 1][0] + gap : xMin;
      const upper = index < knots.length - 1 ? knots[index + 1][0] - gap : xMax;
      const nextX = round3(clampNumber(point.x, Math.min(lower, upper), Math.max(lower, upper)));
      const nextY = round3(clampNumber(point.y, yMin, yMax));
      knots[index] = [nextX, nextY];
      onChange({ kind: 'piecewise', knots });
      return;
    }
    if (curve.kind === 'linear') {
      const linear = curve as LinearCurve;
      const denom = xMax - xMin;
      if (Math.abs(denom) < 1e-6) return;
      if (target.kind === 'linear-left') {
        const yAtMax = linear.slope * xMax + linear.intercept;
        const slope = round3((yAtMax - point.y) / denom);
        const intercept = round3(point.y - slope * xMin);
        onChange({ ...linear, slope, intercept });
      } else if (target.kind === 'linear-right') {
        const yAtMin = linear.slope * xMin + linear.intercept;
        const slope = round3((point.y - yAtMin) / denom);
        const intercept = round3(yAtMin - slope * xMin);
        onChange({ ...linear, slope, intercept });
      }
      return;
    }
    if (curve.kind === 'exponential') {
      const exp = curve as ExponentialCurve;
      if (target.kind === 'exp-left') {
        const exponent = clampNumber(exp.rate * xMin, -80, 80);
        const factor = Math.exp(exponent);
        if (!Number.isFinite(factor) || Math.abs(factor) < 1e-6) return;
        const base = round3(clampNumber((point.y - exp.offset) / factor, -10, 20));
        onChange({ ...exp, base });
      } else if (target.kind === 'exp-right') {
        if (exp.base === 0 || Math.abs(xMax) < 1e-6) return;
        const ratio = (point.y - exp.offset) / exp.base;
        if (exp.base > 0 && ratio <= 0.001) return;
        if (exp.base < 0 && ratio >= -0.001) return;
        const rate = round3(clampNumber(Math.log(Math.abs(ratio)) / xMax, -5, 5));
        onChange({ ...exp, rate: exp.base > 0 ? rate : -rate });
      }
    }
  };

  const handlePointerMove = (event: ReactPointerEvent<SVGSVGElement>) => {
    const target = dragRef.current;
    if (!target) return;
    const point = toData(event.clientX, event.clientY);
    if (point) applyDrag(target, point);
  };

  const endDrag = () => {
    dragRef.current = null;
  };

  const startDrag = (event: ReactPointerEvent<SVGCircleElement>, target: DragTarget, knotIndex?: number) => {
    event.stopPropagation();
    event.preventDefault();
    dragRef.current = target;
    if (knotIndex !== undefined) setActiveKnot(knotIndex);
    try {
      event.currentTarget.focus();
    } catch {
      // Ignore focus failures in non-browser environments.
    }
    try {
      event.currentTarget.setPointerCapture(event.pointerId);
    } catch {
      // Pointer capture is a progressive enhancement.
    }
  };

  const handleKeyAdjust = (
    event: ReactKeyboardEvent<SVGCircleElement>,
    target: DragTarget,
    currentX: number,
    currentY: number,
  ) => {
    const xStep = xRange / 60;
    const yStep = yRange / 60;
    let dx = 0;
    let dy = 0;
    switch (event.key) {
      case 'ArrowLeft':
        dx = -xStep;
        break;
      case 'ArrowRight':
        dx = xStep;
        break;
      case 'ArrowUp':
        dy = yStep;
        break;
      case 'ArrowDown':
        dy = -yStep;
        break;
      case 'Delete':
      case 'Backspace':
        if (target.kind === 'knot' && curve.kind === 'piecewise' && curve.knots.length > 1) {
          event.preventDefault();
          const knots = curve.knots.filter((_, index) => index !== target.index);
          setActiveKnot(null);
          onChange({ kind: 'piecewise', knots });
        }
        return;
      default:
        return;
    }
    event.preventDefault();
    applyDrag(target, {
      x: clampNumber(currentX + dx, xMin, xMax),
      y: clampNumber(currentY + dy, yMin, yMax),
    });
  };

  const addKnot = () => {
    if (curve.kind !== 'piecewise') return;
    const knots = curve.knots.map(([x, y]) => [x, y] as [number, number]);
    if (knots.length === 0) {
      knots.push([xMin, yMin]);
    } else {
      // Insert in the widest gap so new knots stay useful.
      let bestIndex = -1;
      let bestGap = -1;
      for (let i = 0; i < knots.length - 1; i += 1) {
        const gap = knots[i + 1][0] - knots[i][0];
        if (gap > bestGap) {
          bestGap = gap;
          bestIndex = i;
        }
      }
      const edgeGap = xMax - knots[knots.length - 1][0];
      if (edgeGap > bestGap) {
        knots.push([round3(xMax), round3(evaluateCurve(curve, xMax))]);
      } else if (bestIndex >= 0) {
        const [x0, y0] = knots[bestIndex];
        const [x1, y1] = knots[bestIndex + 1];
        knots.splice(bestIndex + 1, 0, [round3((x0 + x1) / 2), round3((y0 + y1) / 2)]);
      } else {
        knots.push([round3((knots[0][0] + xMax) / 2), knots[0][1]]);
      }
    }
    setActiveKnot(Math.min(knots.length - 1, knots.length - 1));
    onChange({ kind: 'piecewise', knots });
  };

  const removeActiveKnot = () => {
    if (curve.kind !== 'piecewise' || curve.knots.length <= 1) return;
    const index = activeKnot ?? curve.knots.length - 1;
    if (index < 0 || index >= curve.knots.length) return;
    const knots = curve.knots.filter((_, i) => i !== index);
    setActiveKnot(null);
    onChange({ kind: 'piecewise', knots });
  };

  const handleKindChange = (value: string) => {
    const nextKind = value as CurveKind;
    setActiveKnot(null);
    onChange(convertCurve(curve, nextKind, xMin, xMax, yMin, yMax));
  };

  const handleDoubleClick = (event: ReactPointerEvent<SVGSVGElement>) => {
    if (curve.kind !== 'piecewise') return;
    const point = toData(event.clientX, event.clientY);
    if (!point) return;
    const knots = curve.knots.map(([x, y]) => [x, y] as [number, number]);
    knots.push([round3(point.x), round3(point.y)]);
    knots.sort((a, b) => a[0] - b[0]);
    setActiveKnot(knots.findIndex(([x, y]) => x === round3(point.x) && y === round3(point.y)));
    onChange({ kind: 'piecewise', knots });
  };

  const linearHandles =
    curve.kind === 'linear'
      ? [
          { x: xMin, y: clampNumber(evaluateCurve(curve, xMin), yMin - yRange, yMax + yRange) },
          { x: xMax, y: clampNumber(evaluateCurve(curve, xMax), yMin - yRange, yMax + yRange) },
        ]
      : [];
  const expHandles =
    curve.kind === 'exponential'
      ? [
          { x: xMin, y: clampNumber(evaluateCurve(curve, xMin), yMin - yRange, yMax + yRange) },
          { x: xMax, y: clampNumber(evaluateCurve(curve, xMax), yMin - yRange, yMax + yRange) },
        ]
      : [];

  return (
    <div className={`np-curve-editor${compact ? ' is-compact' : ''}${className ? ` ${className}` : ''}`}>
      <div className="np-curve-toolbar">
        <Select
          aria-label="Curve type"
          value={curve.kind}
          onChange={handleKindChange}
          options={KIND_OPTIONS}
          className="np-select-sm"
        />
        <code className="np-curve-formula">{curveFormula(curve)}</code>
      </div>

      <div className="np-curve-canvas-wrap">
        <svg
          ref={svgRef}
          className="np-curve-canvas"
          viewBox={`0 0 ${VIEW_W} ${VIEW_H}`}
          role="img"
          aria-label={`${curveFormula(curve)} — drag the handles or edit parameters below`}
          onPointerMove={handlePointerMove}
          onPointerUp={endDrag}
          onPointerCancel={endDrag}
          onPointerLeave={endDrag}
          onDoubleClick={curve.kind === 'piecewise' ? handleDoubleClick : undefined}
        >
          <defs>
            <clipPath id={clipId}>
              <rect x={MARGIN.left} y={MARGIN.top} width={PLOT_W} height={PLOT_H} />
            </clipPath>
          </defs>
          <rect
            x={MARGIN.left}
            y={MARGIN.top}
            width={PLOT_W}
            height={PLOT_H}
            className="np-curve-plot-bg"
            rx={8}
          />
          {xTicks.map((tick) => (
            <g key={`x-${tick}`}>
              <line
                x1={mapX(tick)}
                x2={mapX(tick)}
                y1={MARGIN.top}
                y2={MARGIN.top + PLOT_H}
                className="np-chart-grid"
              />
              <text
                x={mapX(tick)}
                y={MARGIN.top + PLOT_H + 18}
                textAnchor="middle"
                className="np-chart-axis-text"
              >
                {Number.isInteger(tick) ? tick : tick.toFixed(1)}
              </text>
            </g>
          ))}
          {yTicks.map((tick) => (
            <g key={`y-${tick}`}>
              <line
                x1={MARGIN.left}
                x2={MARGIN.left + PLOT_W}
                y1={mapY(tick)}
                y2={mapY(tick)}
                className="np-chart-grid"
              />
              <text
                x={MARGIN.left - 8}
                y={mapY(tick) + 4}
                textAnchor="end"
                className="np-chart-axis-text"
              >
                {Number.isInteger(tick) ? tick : tick.toFixed(2).replace(/0+$/, '').replace(/\.$/, '')}
              </text>
            </g>
          ))}
          <g clipPath={`url(#${clipId})`}>
            <path d={areaPath} className="np-curve-area" />
            <path d={linePath} className="np-curve-line" />
          </g>
          <line
            x1={MARGIN.left}
            x2={MARGIN.left + PLOT_W}
            y1={MARGIN.top + PLOT_H}
            y2={MARGIN.top + PLOT_H}
            className="np-chart-axis"
          />
          <line
            x1={MARGIN.left}
            x2={MARGIN.left}
            y1={MARGIN.top}
            y2={MARGIN.top + PLOT_H}
            className="np-chart-axis"
          />

          {curve.kind === 'linear'
            ? linearHandles.map((handle, index) => {
                const target: DragTarget = index === 0 ? { kind: 'linear-left' } : { kind: 'linear-right' };
                const cx = mapX(handle.x);
                const cy = mapY(clampNumber(handle.y, yMin, yMax));
                return (
                  <circle
                    key={`lin-${index}`}
                    cx={clampNumber(cx, MARGIN.left, MARGIN.left + PLOT_W)}
                    cy={cy}
                    r={8}
                    tabIndex={0}
                    role="button"
                    className="np-curve-handle"
                    aria-label={`${index === 0 ? 'Left' : 'Right'} endpoint at x ${round3(handle.x)}, y ${round3(handle.y)}. Use arrow keys to adjust.`}
                    onPointerDown={(event) => startDrag(event, target)}
                    onKeyDown={(event) => handleKeyAdjust(event, target, handle.x, handle.y)}
                  />
                );
              })
            : null}

          {curve.kind === 'exponential'
            ? expHandles.map((handle, index) => {
                const target: DragTarget = index === 0 ? { kind: 'exp-left' } : { kind: 'exp-right' };
                const cx = mapX(handle.x);
                const cy = mapY(clampNumber(handle.y, yMin, yMax));
                return (
                  <circle
                    key={`exp-${index}`}
                    cx={clampNumber(cx, MARGIN.left, MARGIN.left + PLOT_W)}
                    cy={cy}
                    r={8}
                    tabIndex={0}
                    role="button"
                    className="np-curve-handle"
                    aria-label={`${index === 0 ? 'Base' : 'Rate'} endpoint at x ${round3(handle.x)}, y ${round3(handle.y)}. Use arrow keys to adjust.`}
                    onPointerDown={(event) => startDrag(event, target)}
                    onKeyDown={(event) => handleKeyAdjust(event, target, handle.x, handle.y)}
                  />
                );
              })
            : null}

          {curve.kind === 'piecewise'
            ? curve.knots.map(([x, y], index) => {
                const target: DragTarget = { kind: 'knot', index };
                const isActive = activeKnot === index;
                return (
                  <circle
                    key={`knot-${index}`}
                    cx={clampNumber(mapX(x), MARGIN.left, MARGIN.left + PLOT_W)}
                    cy={clampNumber(mapY(clampNumber(y, yMin, yMax)), MARGIN.top, MARGIN.top + PLOT_H)}
                    r={isActive ? 9 : 7}
                    tabIndex={0}
                    role="button"
                    className={`np-curve-handle${isActive ? ' is-active' : ''}`}
                    aria-label={`Knot ${index + 1} at x ${round3(x)}, y ${round3(y)}. Arrow keys adjust, Delete removes.`}
                    onPointerDown={(event) => startDrag(event, target, index)}
                    onFocus={() => setActiveKnot(index)}
                    onKeyDown={(event) => handleKeyAdjust(event, target, x, y)}
                  />
                );
              })
            : null}
        </svg>
        {curve.kind === 'piecewise' ? (
          <p className="np-curve-tip">Drag knots to reshape · double-click the plot to add a knot · arrow keys fine-tune.</p>
        ) : (
          <p className="np-curve-tip">Drag the amber endpoints to tune the curve, or edit exact values below.</p>
        )}
      </div>

      {validationError ? (
        <p className="np-curve-error" role="alert">
          {validationError}
        </p>
      ) : null}

      <div className="np-curve-params">
        {curve.kind === 'linear' ? (
          <>
            <label className="np-curve-param">
              <span>Slope</span>
              <NumberInput
                ariaLabel="Slope"
                value={curve.slope}
                step={0.01}
                inputSize="sm"
                onChange={(slope) => onChange({ ...curve, slope })}
              />
            </label>
            <label className="np-curve-param">
              <span>Intercept</span>
              <NumberInput
                ariaLabel="Intercept"
                value={curve.intercept}
                step={0.01}
                inputSize="sm"
                onChange={(intercept) => onChange({ ...curve, intercept })}
              />
            </label>
            <label className="np-curve-param">
              <span>Clamp min</span>
              <OptionalNumberInput
                ariaLabel="Clamp minimum"
                value={curve.clamp_min}
                onChange={(clamp_min) => onChange({ ...curve, clamp_min })}
              />
            </label>
            <label className="np-curve-param">
              <span>Clamp max</span>
              <OptionalNumberInput
                ariaLabel="Clamp maximum"
                value={curve.clamp_max}
                onChange={(clamp_max) => onChange({ ...curve, clamp_max })}
              />
            </label>
          </>
        ) : null}

        {curve.kind === 'exponential' ? (
          <>
            <label className="np-curve-param">
              <span>Base</span>
              <NumberInput
                ariaLabel="Base"
                value={curve.base}
                step={0.05}
                inputSize="sm"
                onChange={(base) => onChange({ ...curve, base })}
              />
            </label>
            <label className="np-curve-param">
              <span>Rate</span>
              <NumberInput
                ariaLabel="Rate"
                value={curve.rate}
                step={0.01}
                inputSize="sm"
                onChange={(rate) => onChange({ ...curve, rate })}
              />
            </label>
            <label className="np-curve-param">
              <span>Offset</span>
              <NumberInput
                ariaLabel="Offset"
                value={curve.offset}
                step={0.05}
                inputSize="sm"
                onChange={(offset) => onChange({ ...curve, offset })}
              />
            </label>
            <label className="np-curve-param">
              <span>Clamp min</span>
              <OptionalNumberInput
                ariaLabel="Clamp minimum"
                value={curve.clamp_min}
                onChange={(clamp_min) => onChange({ ...curve, clamp_min })}
              />
            </label>
            <label className="np-curve-param">
              <span>Clamp max</span>
              <OptionalNumberInput
                ariaLabel="Clamp maximum"
                value={curve.clamp_max}
                onChange={(clamp_max) => onChange({ ...curve, clamp_max })}
              />
            </label>
          </>
        ) : null}

        {curve.kind === 'piecewise' ? (
          <div className="np-knot-editor">
            <div className="np-knot-list">
              {curve.knots.map(([x, y], index) => (
                <div
                  key={`${index}-${curve.knots.length}`}
                  className={`np-knot-row${activeKnot === index ? ' is-active' : ''}`}
                >
                  <span className="np-knot-index">#{index + 1}</span>
                  <label>
                    <span className="np-sr-only">Knot {index + 1} x</span>
                    <NumberInput
                      ariaLabel={`Knot ${index + 1} x`}
                      value={x}
                      step={0.1}
                      min={xMin}
                      max={xMax}
                      inputSize="sm"
                      onChange={(nextX) => {
                        const knots = curve.knots.map(([kx, ky]) => [kx, ky] as [number, number]);
                        knots[index] = [round3(clampNumber(nextX, xMin, xMax)), y];
                        knots.sort((a, b) => a[0] - b[0]);
                        onChange({ kind: 'piecewise', knots });
                      }}
                    />
                  </label>
                  <label>
                    <span className="np-sr-only">Knot {index + 1} y</span>
                    <NumberInput
                      ariaLabel={`Knot ${index + 1} y`}
                      value={y}
                      step={0.05}
                      inputSize="sm"
                      onChange={(nextY) => {
                        const knots = curve.knots.map(([kx, ky]) => [kx, ky] as [number, number]);
                        knots[index] = [x, round3(nextY)];
                        onChange({ kind: 'piecewise', knots });
                      }}
                    />
                  </label>
                </div>
              ))}
            </div>
            <div className="np-knot-actions">
              <button type="button" className="np-btn np-btn-sm" onClick={addKnot}>
                Add knot
              </button>
              <button
                type="button"
                className="np-btn np-btn-sm"
                onClick={removeActiveKnot}
                disabled={curve.knots.length <= 1}
              >
                Remove knot
              </button>
            </div>
          </div>
        ) : null}
      </div>
    </div>
  );
}

// Re-export the curve type for convenience in consumers that only import the editor.
export type { Curve as CurveEditorCurve, PiecewiseCurve };
