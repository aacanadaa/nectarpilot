import { useId, type ReactNode } from 'react';

export interface ToggleProps {
  label?: ReactNode;
  description?: ReactNode;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  hideLabel?: boolean;
  ariaLabel?: string;
  className?: string;
}

export function Toggle({
  label,
  description,
  checked,
  onChange,
  disabled,
  hideLabel,
  ariaLabel,
  className,
}: ToggleProps) {
  const id = useId();
  return (
    <div className={`np-toggle-row${disabled ? ' is-disabled' : ''}${className ? ` ${className}` : ''}`}>
      {!hideLabel && (label !== undefined || description !== undefined) ? (
        <div className="np-toggle-text">
          {label !== undefined ? (
            <span className="np-toggle-label" id={`${id}-label`}>
              {label}
            </span>
          ) : null}
          {description !== undefined ? <span className="np-toggle-desc">{description}</span> : null}
        </div>
      ) : null}
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        aria-label={ariaLabel ?? (typeof label === 'string' ? label : undefined)}
        aria-labelledby={!ariaLabel && typeof label === 'string' ? `${id}-label` : undefined}
        disabled={disabled}
        className={`np-switch${checked ? ' is-on' : ''}`}
        onClick={() => onChange(!checked)}
      >
        <span className="np-switch-thumb" aria-hidden="true" />
      </button>
    </div>
  );
}
