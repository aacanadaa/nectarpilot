import type { ReactNode } from 'react';

export interface CardProps {
  title?: ReactNode;
  subtitle?: ReactNode;
  icon?: ReactNode;
  actions?: ReactNode;
  children?: ReactNode;
  className?: string;
  id?: string;
  tone?: 'default' | 'honey' | 'danger' | 'flat';
}

export function Card({ title, subtitle, icon, actions, children, className, id, tone = 'default' }: CardProps) {
  const hasHeader = title !== undefined || subtitle !== undefined || actions !== undefined || icon !== undefined;
  return (
    <section id={id} className={`np-card np-card-${tone}${className ? ` ${className}` : ''}`}>
      {hasHeader ? (
        <header className="np-card-header">
          <div className="np-card-heading">
            {icon ? (
              <span className="np-card-icon" aria-hidden="true">
                {icon}
              </span>
            ) : null}
            <div>
              {title !== undefined ? <h2 className="np-card-title">{title}</h2> : null}
              {subtitle !== undefined ? <p className="np-card-subtitle">{subtitle}</p> : null}
            </div>
          </div>
          {actions ? <div className="np-card-actions">{actions}</div> : null}
        </header>
      ) : null}
      <div className="np-card-body">{children}</div>
    </section>
  );
}
