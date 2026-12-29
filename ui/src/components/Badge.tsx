import type { ReactNode } from 'react';

export type BadgeTone =
  | 'neutral'
  | 'honey'
  | 'ok'
  | 'warn'
  | 'danger'
  | 'blue'
  | 'red'
  | 'violet';

export interface BadgeProps {
  children: ReactNode;
  tone?: BadgeTone;
  dot?: boolean;
  pulse?: boolean;
  icon?: ReactNode;
  title?: string;
  className?: string;
}

export function Badge({ children, tone = 'neutral', dot, pulse, icon, title, className }: BadgeProps) {
  return (
    <span
      className={`np-badge np-badge-${tone}${pulse ? ' np-badge-pulse' : ''}${className ? ` ${className}` : ''}`}
      title={title}
    >
      {dot ? <span className="np-badge-dot" aria-hidden="true" /> : null}
      {icon ? <span className="np-badge-icon" aria-hidden="true">{icon}</span> : null}
      {children}
    </span>
  );
}
