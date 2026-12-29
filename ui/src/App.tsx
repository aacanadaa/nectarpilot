import { useEffect, useState } from 'react';
import { IpcProvider } from './lib/ipcContext';
import { usePathValue } from './lib/store';
import { ToastProvider } from './components/Toast';
import { MainWindow } from './windows/MainWindow';
import { DashboardWindow } from './windows/DashboardWindow';
import { RelayWindow } from './windows/RelayWindow';
import { StudioWindow } from './windows/StudioWindow';

export type WindowKind = 'main' | 'dashboard' | 'relay' | 'studio' | 'unknown';

export function getWindowKind(search: string = typeof window !== 'undefined' ? window.location.search : ''): {
  kind: WindowKind;
  requested?: string;
} {
  const params = new URLSearchParams(search);
  const requested = params.get('window');
  if (requested === null || requested === '' || requested === 'main') return { kind: 'main' };
  if (requested === 'dashboard' || requested === 'relay' || requested === 'studio') {
    return { kind: requested };
  }
  return { kind: 'unknown', requested };
}

function ThemeController() {
  const appearance = usePathValue<Record<string, unknown>>('settings.appearance', {});
  const theme = String(appearance.theme ?? 'dark');
  const colorScheme = String(appearance.colorScheme ?? 'amber');
  const reducedMotion = Boolean(appearance.reducedMotion);

  useEffect(() => {
    const root = document.documentElement;
    const apply = () => {
      let resolved = theme;
      if (theme === 'system') {
        const prefersDark =
          typeof window.matchMedia === 'function' &&
          window.matchMedia('(prefers-color-scheme: dark)').matches;
        resolved = prefersDark ? 'dark' : 'light';
      }
      root.dataset.theme = resolved === 'light' ? 'light' : 'dark';
      root.dataset.accent = colorScheme;
      root.dataset.reducedMotion = reducedMotion ? 'true' : 'false';
    };
    apply();
    if (theme !== 'system' || typeof window.matchMedia !== 'function') return undefined;
    const media = window.matchMedia('(prefers-color-scheme: dark)');
    const listener = () => apply();
    if (typeof media.addEventListener === 'function') {
      media.addEventListener('change', listener);
      return () => media.removeEventListener('change', listener);
    }
    return undefined;
  }, [theme, colorScheme, reducedMotion]);

  return null;
}

function UnknownWindow({ requested }: { requested?: string }) {
  return (
    <div className="np-window np-unknown-window" data-window="unknown">
      <div className="np-card np-unknown-card">
        <h1 className="np-window-heading">Unknown window</h1>
        <p className="np-preview-text">
          No window is registered as <code>{requested ?? '(empty)'}</code>.
        </p>
        <p className="np-hint">
          Valid targets: <code>?window=dashboard</code>, <code>?window=relay</code>, <code>?window=studio</code>, or the
          default main window.
        </p>
        <a className="np-btn np-btn-primary" href="./">
          Open NectarPilot main window
        </a>
      </div>
    </div>
  );
}

export function WindowRouter({ route }: { route?: { kind: WindowKind; requested?: string } }) {
  const { kind, requested } = route ?? getWindowKind();
  switch (kind) {
    case 'dashboard':
      return <DashboardWindow />;
    case 'relay':
      return <RelayWindow />;
    case 'studio':
      return <StudioWindow />;
    case 'main':
      return <MainWindow />;
    default:
      return <UnknownWindow requested={requested} />;
  }
}

export function App() {
  const [route] = useState(() => getWindowKind());
  return (
    <ToastProvider>
      <IpcProvider>
        <ThemeController />
        <WindowRouter route={route} />
      </IpcProvider>
    </ToastProvider>
  );
}
