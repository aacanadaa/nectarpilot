import { useMemo } from 'react';

export interface BarDatum {
  label: string;
  value: number;
  color?: string;
}

export interface BarChartProps {
  data: readonly BarDatum[];
  ariaLabel: string;
  height?: number;
  formatValue?: (value: number) => string;
  layout?: 'vertical' | 'horizontal';
  color?: string;
}

const VIEW_W = 640;

function defaultFormat(value: number): string {
  const abs = Math.abs(value);
  if (abs >= 1_000_000) return `${(value / 1_000_000).toFixed(1)}M`;
  if (abs >= 1_000) return `${(value / 1_000).toFixed(1)}K`;
  return Number.isInteger(value) ? String(value) : value.toFixed(1);
}

function niceMax(value: number): number {
  if (value <= 0) return 1;
  const magnitude = 10 ** Math.floor(Math.log10(value));
  const normalized = value / magnitude;
  const step = normalized <= 1 ? 1 : normalized <= 2 ? 2 : normalized <= 5 ? 5 : 10;
  return step * magnitude;
}

function shortLabel(label: string, max = 11): string {
  return label.length > max ? `${label.slice(0, max - 1)}…` : label;
}

export function BarChart({
  data,
  ariaLabel,
  height = 220,
  formatValue = defaultFormat,
  layout = 'vertical',
  color = 'var(--honey)',
}: BarChartProps) {
  const maxValue = useMemo(() => {
    const raw = Math.max(1, ...data.map((entry) => Math.max(0, entry.value)));
    return layout === 'vertical' ? niceMax(raw) : raw;
  }, [data, layout]);

  if (data.length === 0) {
    return (
      <figure className="np-chart np-bar-chart">
        <div className="np-chart-empty">No chart data available.</div>
      </figure>
    );
  }

  const srTable = (
    <table className="np-sr-only">
      <caption>{ariaLabel}</caption>
      <thead>
        <tr>
          <th>Category</th>
          <th>Value</th>
        </tr>
      </thead>
      <tbody>
        {data.map((entry, index) => (
          <tr key={`${entry.label}-${index}`}>
            <td>{entry.label}</td>
            <td>{formatValue(entry.value)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );

  if (layout === 'horizontal') {
    const rowH = 30;
    const labelW = 112;
    const valueW = 62;
    const plotW = VIEW_W - labelW - valueW - 16;
    const chartH = Math.max(80, data.length * rowH + 16);
    return (
      <figure className="np-chart np-bar-chart np-bar-chart-horizontal">
        <svg viewBox={`0 0 ${VIEW_W} ${chartH}`} className="np-chart-svg" role="img" aria-label={ariaLabel}>
          {data.map((entry, index) => {
            const y = 8 + index * rowH;
            const width = Math.max(0, (Math.max(0, entry.value) / maxValue) * plotW);
            return (
              <g key={`${entry.label}-${index}`}>
                <title>{`${entry.label}: ${formatValue(entry.value)}`}</title>
                <text x={labelW - 10} y={y + rowH / 2 + 4} textAnchor="end" className="np-chart-axis-text">
                  {shortLabel(entry.label, 15)}
                </text>
                <rect
                  x={labelW}
                  y={y + 6}
                  width={plotW}
                  height={rowH - 12}
                  rx={5}
                  className="np-bar-track"
                />
                <rect
                  x={labelW}
                  y={y + 6}
                  width={width}
                  height={rowH - 12}
                  rx={5}
                  fill={entry.color ?? color}
                  className="np-bar-fill"
                />
                <text
                  x={labelW + plotW + 8}
                  y={y + rowH / 2 + 4}
                  className="np-chart-axis-text np-bar-value-text"
                >
                  {formatValue(entry.value)}
                </text>
              </g>
            );
          })}
        </svg>
        {srTable}
      </figure>
    );
  }

  const margin = { left: 50, right: 16, top: 24, bottom: 36 };
  const plotW = VIEW_W - margin.left - margin.right;
  const plotH = height - margin.top - margin.bottom;
  const band = plotW / data.length;
  const barW = Math.min(56, Math.max(10, band * 0.58));
  const baseline = margin.top + plotH;
  const yTicks = Array.from({ length: 5 }, (_, index) => (maxValue * index) / 4);
  const showValues = data.length <= 8;
  const labelEvery = data.length > 10 ? Math.ceil(data.length / 8) : 1;

  return (
    <figure className="np-chart np-bar-chart">
      <svg viewBox={`0 0 ${VIEW_W} ${height}`} className="np-chart-svg" role="img" aria-label={ariaLabel}>
        {yTicks.map((tick) => (
          <g key={`tick-${tick}`}>
            <line
              x1={margin.left}
              x2={margin.left + plotW}
              y1={baseline - (tick / maxValue) * plotH}
              y2={baseline - (tick / maxValue) * plotH}
              className="np-chart-grid"
            />
            <text
              x={margin.left - 8}
              y={baseline - (tick / maxValue) * plotH + 4}
              textAnchor="end"
              className="np-chart-axis-text"
            >
              {defaultFormat(tick)}
            </text>
          </g>
        ))}
        <line
          x1={margin.left}
          x2={margin.left + plotW}
          y1={baseline}
          y2={baseline}
          className="np-chart-axis"
        />
        {data.map((entry, index) => {
          const barHeight = Math.max(0, (Math.max(0, entry.value) / maxValue) * plotH);
          const x = margin.left + index * band + (band - barW) / 2;
          const y = baseline - barHeight;
          return (
            <g key={`${entry.label}-${index}`}>
              <title>{`${entry.label}: ${formatValue(entry.value)}`}</title>
              <rect
                x={x}
                y={y}
                width={barW}
                height={barHeight}
                rx={Math.min(6, barW / 2)}
                fill={entry.color ?? color}
                className="np-bar-fill"
              />
              {showValues && entry.value > 0 ? (
                <text
                  x={x + barW / 2}
                  y={y - 6}
                  textAnchor="middle"
                  className="np-chart-value-text"
                >
                  {formatValue(entry.value)}
                </text>
              ) : null}
              {index % labelEvery === 0 ? (
                <text
                  x={margin.left + index * band + band / 2}
                  y={baseline + 19}
                  textAnchor="middle"
                  className="np-chart-axis-text"
                >
                  {shortLabel(entry.label, data.length > 9 ? 7 : 12)}
                </text>
              ) : null}
            </g>
          );
        })}
      </svg>
      {srTable}
    </figure>
  );
}
