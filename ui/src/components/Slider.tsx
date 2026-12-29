import { useId, type ReactNode } from 'react';

export interface SliderProps {
  label?: ReactNode;
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (value: number) => void;
  unit?: string;
  formatValue?: (value: number) => string;
  description?: ReactNode;
  disabled?: boolean;
  ariaLabel?: string;
  compact?: boolean;
}

export function Slider({
  label,
  value,
  min,
  max,
  step = 1,
  onChange,
  unit,
  formatValue,
  description,
  disabled,
  ariaLabel,
  compact,
}: SliderProps) {
  const id = useId();
  const safeValue = Number.isFinite(value) ? value : min;
  const display = formatValue ? formatValue(safeValue) : `${safeValue}${unit ? ` ${unit}` : ''}`;
  return (
    <div className={`np-field np-slider-field${disabled ? ' is-disabled' : ''}${compact ? ' is-compact' : ''}`}>
      {label !== undefined ? (
        <div className="np-field-head">
          <label htmlFor={id} className="np-field-label">
            {label}
          </label>
          <output htmlFor={id} className="np-slider-value">
            {display}
          </output>
        </div>
      ) : null}
      <input
        id={id}
        type="range"
        className="np-slider"
        min={min}
        max={max}
        step={step}
        value={safeValue}
        disabled={disabled}
        aria-label={ariaLabel ?? (typeof label === 'string' ? undefined : 'Value')}
        aria-valuetext={display}
        onChange={(event) => onChange(Number(event.target.value))}
      />
      {description ? <p className="np-field-hint">{description}</p> : null}
    </div>
  );
}
