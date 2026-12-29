import {
  useEffect,
  useId,
  useState,
  type CSSProperties,
  type InputHTMLAttributes,
  type ReactNode,
  type SelectHTMLAttributes,
} from 'react';

export function Field({
  label,
  hint,
  htmlFor,
  children,
  className,
}: {
  label?: ReactNode;
  hint?: ReactNode;
  htmlFor?: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={`np-field${className ? ` ${className}` : ''}`}>
      {label !== undefined ? (
        <label className="np-field-label" htmlFor={htmlFor}>
          {label}
        </label>
      ) : null}
      {children}
      {hint ? <p className="np-field-hint">{hint}</p> : null}
    </div>
  );
}

export interface TextInputProps extends InputHTMLAttributes<HTMLInputElement> {
  inputSize?: 'sm' | 'md';
}

export function TextInput({ className, inputSize = 'md', ...rest }: TextInputProps) {
  return <input {...rest} className={`np-input np-input-${inputSize}${className ? ` ${className}` : ''}`} />;
}

export interface SelectProps extends Omit<SelectHTMLAttributes<HTMLSelectElement>, 'onChange'> {
  value: string;
  onChange: (value: string) => void;
  options: readonly { value: string; label: string; disabled?: boolean }[];
}

export function Select({ value, onChange, options, className, ...rest }: SelectProps) {
  return (
    <select
      {...rest}
      value={value}
      className={`np-select${className ? ` ${className}` : ''}`}
      onChange={(event) => onChange(event.target.value)}
    >
      {options.map((option) => (
        <option key={option.value} value={option.value} disabled={option.disabled}>
          {option.label}
        </option>
      ))}
    </select>
  );
}

export interface NumberInputProps {
  value: number;
  onChange: (value: number) => void;
  min?: number;
  max?: number;
  step?: number;
  unit?: string;
  ariaLabel: string;
  id?: string;
  disabled?: boolean;
  inputSize?: 'sm' | 'md';
}

export function NumberInput({
  value,
  onChange,
  min,
  max,
  step = 1,
  unit,
  ariaLabel,
  id,
  disabled,
  inputSize = 'md',
}: NumberInputProps) {
  const [text, setText] = useState(() => String(value));
  useEffect(() => {
    setText(String(value));
  }, [value]);
  return (
    <span className="np-number-input">
      <input
        id={id}
        type="number"
        className={`np-input np-input-${inputSize}`}
        value={text}
        min={min}
        max={max}
        step={step}
        disabled={disabled}
        aria-label={ariaLabel}
        onChange={(event) => {
          const next = event.target.value;
          setText(next);
          if (next.trim() === '') return;
          const parsed = Number(next);
          if (!Number.isFinite(parsed)) return;
          let clamped = parsed;
          if (min !== undefined) clamped = Math.max(min, clamped);
          if (max !== undefined) clamped = Math.min(max, clamped);
          onChange(clamped);
        }}
        onBlur={() => setText(String(value))}
      />
      {unit ? <span className="np-number-unit">{unit}</span> : null}
    </span>
  );
}

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
  icon?: ReactNode;
  disabled?: boolean;
}

export function Segmented<T extends string>({
  options,
  value,
  onChange,
  ariaLabel,
  className,
}: {
  options: readonly SegmentedOption<T>[];
  value: T;
  onChange: (value: T) => void;
  ariaLabel: string;
  className?: string;
}) {
  return (
    <div className={`np-segmented${className ? ` ${className}` : ''}`} role="group" aria-label={ariaLabel}>
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          className={`np-segment${option.value === value ? ' is-active' : ''}`}
          aria-pressed={option.value === value}
          disabled={option.disabled}
          onClick={() => onChange(option.value)}
        >
          {option.icon ? (
            <span className="np-segment-icon" aria-hidden="true">
              {option.icon}
            </span>
          ) : null}
          {option.label}
        </button>
      ))}
    </div>
  );
}

export function ProgressBar({
  value,
  max = 100,
  label,
  color,
  tone = 'honey',
  showValue = false,
  size = 'md',
}: {
  value: number;
  max?: number;
  label?: string;
  color?: string;
  tone?: 'honey' | 'ok' | 'danger' | 'blue' | 'violet';
  showValue?: boolean;
  size?: 'sm' | 'md' | 'lg';
}) {
  const safeMax = max > 0 ? max : 100;
  const clamped = Math.max(0, Math.min(safeMax, Number.isFinite(value) ? value : 0));
  const percent = (clamped / safeMax) * 100;
  return (
    <div className={`np-progress np-progress-${size}`}>
      <div
        className={`np-progress-track np-progress-${tone}`}
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={safeMax}
        aria-valuenow={Math.round(clamped)}
      >
        <span
          className="np-progress-fill"
          style={{ width: `${percent}%`, ...(color ? { background: color } : {}) }}
        />
      </div>
      {showValue ? <span className="np-progress-value">{Math.round(percent)}%</span> : null}
    </div>
  );
}

export function StatTile({
  label,
  value,
  hint,
  icon,
  tone = 'default',
}: {
  label: string;
  value: ReactNode;
  hint?: ReactNode;
  icon?: ReactNode;
  tone?: 'default' | 'honey' | 'ok' | 'danger' | 'blue';
}) {
  return (
    <div className={`np-stat np-stat-${tone}`}>
      <div className="np-stat-head">
        <span className="np-stat-label">{label}</span>
        {icon ? (
          <span className="np-stat-icon" aria-hidden="true">
            {icon}
          </span>
        ) : null}
      </div>
      <div className="np-stat-value">{value}</div>
      {hint ? <div className="np-stat-hint">{hint}</div> : null}
    </div>
  );
}

export function Chip({
  label,
  active,
  onClick,
  color,
  disabled,
  title,
  className,
}: {
  label: ReactNode;
  active?: boolean;
  onClick?: () => void;
  color?: string;
  disabled?: boolean;
  title?: string;
  className?: string;
}) {
  const style = color ? ({ '--chip-color': color } as CSSProperties) : undefined;
  if (!onClick) {
    return (
      <span className={`np-chip np-chip-static${active ? ' is-active' : ''}${className ? ` ${className}` : ''}`} style={style} title={title}>
        {color ? <span className="np-chip-dot" aria-hidden="true" /> : null}
        {label}
      </span>
    );
  }
  return (
    <button
      type="button"
      className={`np-chip${active ? ' is-active' : ''}${className ? ` ${className}` : ''}`}
      style={style}
      aria-pressed={Boolean(active)}
      disabled={disabled}
      title={title}
      onClick={onClick}
    >
      {color ? <span className="np-chip-dot" aria-hidden="true" /> : null}
      {label}
    </button>
  );
}

export function Kbd({ children }: { children: ReactNode }) {
  return <kbd className="np-kbd">{children}</kbd>;
}

export function EmptyState({
  icon,
  title,
  hint,
}: {
  icon?: ReactNode;
  title: string;
  hint?: string;
}) {
  return (
    <div className="np-empty">
      {icon ? (
        <div className="np-empty-icon" aria-hidden="true">
          {icon}
        </div>
      ) : null}
      <p className="np-empty-title">{title}</p>
      {hint ? <p className="np-empty-hint">{hint}</p> : null}
    </div>
  );
}

export function useAutoId(prefix: string): string {
  const id = useId().replace(/:/g, '');
  return `${prefix}-${id}`;
}
