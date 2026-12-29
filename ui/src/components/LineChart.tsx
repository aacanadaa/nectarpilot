import { useMemo, useRef, useState, type PointerEvent } from 'react';

export interface LineSeries {
  name: string;
  color: string;
  values: number[];
}

export interface LineChartProps {
  series: readonly LineSeries[];
  labels: readonly string[];
  ariaLabel: string;
  height?: number;
  formatValue?: (value: number) => string;
  yMin?: number;
  yMax?: number;
  showLegend?: boolean;
}

const VIEW_W = 640;

function formatTick(value: number): string {
  const abs = Math.abs(value);
  if (abs >= 1_000_000) return `${(value / 1_000_000).toFixed(1)}M`;
  if (abs >= 1_000) return `${(value / 1_000).toFixed(0)}K`;
  if (abs >= 100) return value.toFixed(0);
  return value.toFixed(1).replace(/\.0$/, '');
}

export function LineChart({
  series,
  labels,
  ariaLabel,
  height = 220,
  formatValue,
  yMin,
  yMax,
  showLegend,
}: LineChartProps) {
  const [hoverIndex, setHoverIndex] = useState<number | null>(null);
  const svgRef = useRef<SVGSVGElement | null>(null);
  const margin = { left: 54, right: 18, top: 16, bottom: 28 };
  const plotW = VIEW_W - margin.left - margin.right;
  const plotH = height - margin.top - margin.bottom;

  const pointCount = Math.max(labels.length, ...series.map((entry) => entry.values.length), 0);

  const domain = useMemo(() => {
    const values = series.flatMap((entry) => entry.values).filter((value) => Number.isFinite(value));
    if (values.length === 0) return { low: 0, high: 1 };
    let low = yMin ?? Math.min(...values);
    let high = yMax ?? Math.max(...values);
    if (yMin === undefined) {
      const pad = (high - low || Math.abs(high) || 1) * 0.12;
      low = low >= 0 ? Math.max(0, low - pad) : low - pad;
    }
    if (yMax === undefined) {
      const pad = (high - low || Math.abs(high) || 1) * 0.12;
      high = high + pad;
    }
    if (high <= low) high = low + 1;
    return { low, high };
  }, [series, yMin, yMax]);

  const xFor = (index: number): number => {
    if (pointCount <= 1) return margin.left + plotW / 2;
    return margin.left + (index / (pointCount - 1)) * plotW;
  };
  const yFor = (value: number): number => {
    const clamped = Math.min(domain.high, Math.max(domain.low, value));
    return margin.top + (1 - (clamped - domain.low) / (domain.high - domain.low)) * plotH;
  };

  const yTicks = useMemo(
    () => Array.from({ length: 5 }, (_, index) => domain.low + ((domain.high - domain.low) * index) / 4),
    [domain],
  );

  const xTickIndices = useMemo(() => {
    if (pointCount <= 7) return Array.from({ length: pointCount }, (_, index) => index);
    const step = Math.ceil(pointCount / 6);
    const indices: number[] = [];
    for (let i = 0; i < pointCount; i += step) indices.push(i);
    if (indices[indices.length - 1] !== pointCount - 1) indices.push(pointCount - 1);
    return indices;
  }, [pointCount]);

  const paths = useMemo(
    () =>
      series.map((entry) => {
        const points = entry.values
          .map((value, index) => `${index === 0 ? 'M' : 'L'} ${xFor(index).toFixed(2)} ${yFor(value).toFixed(2)}`)
          .join(' ');
        return { name: entry.name, color: entry.color, points };
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [series, domain, pointCount, plotW, plotH],
  );

  const areaPath = useMemo(() => {
    if (series.length !== 1) return '';
    const entry = series[0];
    if (entry.values.length === 0) return '';
    const baseline = margin.top + plotH;
    const line = entry.values
      .map((value, index) => `${index === 0 ? 'M' : 'L'} ${xFor(index).toFixed(2)} ${yFor(value).toFixed(2)}`)
      .join(' ');
    const lastX = xFor(entry.values.length - 1).toFixed(2);
    const firstX = xFor(0).toFixed(2);
    return `${line} L ${lastX} ${baseline} L ${firstX} ${baseline} Z`;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [series, domain, pointCount, plotW, plotH]);

  const handlePointerMove = (event: PointerEvent<SVGSVGElement>) => {
    const svg = svgRef.current;
    if (!svg || pointCount === 0) return;
    const rect = svg.getBoundingClientRect();
    if (!rect.width) return;
    const px = ((event.clientX - rect.left) / rect.width) * VIEW_W;
    const ratio = Math.min(1, Math.max(0, (px - margin.left) / plotW));
    setHoverIndex(Math.round(ratio * (pointCount - 1)));
  };

  const fmt = formatValue ?? formatTick;
  const tooltipWidth = 176;
  const tooltipHeight = 30 + series.length * 17;
  const hoverX = hoverIndex !== null ? xFor(hoverIndex) : 0;
  const tooltipX =
    hoverIndex === null ? 0 : hoverX + tooltipWidth + 16 > VIEW_W ? hoverX - tooltipWidth - 12 : hoverX + 12;

  return (
    <figure className={`np-chart np-line-chart${hoverIndex !== null ? ' is-hovering' : ''}`}>
      {showLegend ?? series.length > 1 ? (
        <figcaption className="np-chart-legend">
          {series.map((entry) => (
            <span key={entry.name} className="np-legend-item">
              <span className="np-legend-swatch" style={{ background: entry.color }} aria-hidden="true" />
              {entry.name}
            </span>
          ))}
        </figcaption>
      ) : null}
      <svg
        ref={svgRef}
        viewBox={`0 0 ${VIEW_W} ${height}`}
        className="np-chart-svg"
        role="img"
        aria-label={ariaLabel}
        onPointerMove={handlePointerMove}
        onPointerLeave={() => setHoverIndex(null)}
      >
        {yTicks.map((tick) => (
          <g key={`y-${tick}`}>
            <line
              x1={margin.left}
              x2={margin.left + plotW}
              y1={yFor(tick)}
              y2={yFor(tick)}
              className="np-chart-grid"
            />
            <text
              x={margin.left - 8}
              y={yFor(tick) + 4}
              textAnchor="end"
              className="np-chart-axis-text"
            >
              {formatTick(tick)}
            </text>
          </g>
        ))}
        {xTickIndices.map((index) => (
          <text
            key={`x-${index}`}
            x={xFor(index)}
            y={margin.top + plotH + 18}
            textAnchor="middle"
            className="np-chart-axis-text"
          >
            {labels[index] ?? String(index + 1)}
          </text>
        ))}
        <line
          x1={margin.left}
          x2={margin.left + plotW}
          y1={margin.top + plotH}
          y2={margin.top + plotH}
          className="np-chart-axis"
        />
        {areaPath ? <path d={areaPath} fill={series[0].color} className="np-chart-area" /> : null}
        {paths.map((path) => (
          <path
            key={path.name}
            d={path.points}
            fill="none"
            stroke={path.color}
            strokeWidth={2.4}
            strokeLinejoin="round"
            strokeLinecap="round"
            className="np-chart-line"
          />
        ))}
        {pointCount <= 14
          ? series.flatMap((entry) =>
              entry.values.map((value, index) => (
                <circle
                  key={`${entry.name}-${index}`}
                  cx={xFor(index)}
                  cy={yFor(value)}
                  r={2.6}
                  fill={entry.color}
                  className="np-chart-dot"
                />
              )),
            )
          : null}
        {hoverIndex !== null ? (
          <g className="np-chart-hover" pointerEvents="none">
            <line
              x1={hoverX}
              x2={hoverX}
              y1={margin.top}
              y2={margin.top + plotH}
              className="np-chart-crosshair"
            />
            {series.map((entry) => {
              const value = entry.values[hoverIndex];
              if (value === undefined) return null;
              return (
                <circle
                  key={`hover-${entry.name}`}
                  cx={hoverX}
                  cy={yFor(value)}
                  r={4.5}
                  fill={entry.color}
                  stroke="var(--bg-elev)"
                  strokeWidth={1.5}
                />
              );
            })}
            <g transform={`translate(${tooltipX}, ${margin.top + 6})`}>
              <rect
                width={tooltipWidth}
                height={tooltipHeight}
                rx={8}
                className="np-chart-tooltip-bg"
              />
              <text x={12} y={18} className="np-chart-tooltip-title">
                {labels[hoverIndex] ?? `Point ${hoverIndex + 1}`}
              </text>
              {series.map((entry, index) => (
                <g key={`tip-${entry.name}`} transform={`translate(12, ${34 + index * 17})`}>
                  <circle cx={4} cy={-4} r={3} fill={entry.color} />
                  <text x={14} y={0} className="np-chart-tooltip-text">
                    {entry.name}: {fmt(entry.values[hoverIndex] ?? 0)}
                  </text>
                </g>
              ))}
            </g>
          </g>
        ) : null}
      </svg>
      <table className="np-sr-only">
        <caption>{ariaLabel}</caption>
        <thead>
          <tr>
            <th>Label</th>
            {series.map((entry) => (
              <th key={entry.name}>{entry.name}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {labels.map((label, index) => (
            <tr key={`${label}-${index}`}>
              <td>{label}</td>
              {series.map((entry) => (
                <td key={entry.name}>{fmt(entry.values[index] ?? 0)}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </figure>
  );
}
