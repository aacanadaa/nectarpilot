import { useCallback, useEffect, useState, type ReactNode } from 'react';
import {
  Activity,
  ExternalLink,
  FlaskConical,
  Flower2,
  LayoutDashboard,
  Monitor,
  Moon,
  Package,
  Radio,
  Settings as SettingsIcon,
  Sprout,
  Sun,
  Users,
  Wrench,
} from 'lucide-react';
import { usePathValue } from '../lib/store';
import { useIpc } from '../lib/ipcContext';
import { useToast } from '../components/Toast';
import { SafetyBar } from '../components/SafetyBar';
import { GatherTab } from './tabs/GatherTab';
import { CollectTab } from './tabs/CollectTab';
import { PlantersTab } from './tabs/PlantersTab';
import { StatusTab } from './tabs/StatusTab';
import { ToolsTab } from './tabs/ToolsTab';
import { SettingsTab } from './tabs/SettingsTab';
import { formatClock } from '../lib/format';

type MainTabId = 'gather' | 'collect' | 'planters' | 'status' | 'tools' | 'settings';

interface TabDef {
  id: MainTabId;
  label: string;
  subtitle: string;
  icon: ReactNode;
}

interface EngineState {
  status?: string;
  kill_switch?: boolean;
  dry_run?: boolean;
}

interface RemoteSession {
  active?: boolean;
  permission?: 'view' | 'control' | null;
  guest?: string;
  since?: string | null;
}

const TABS: TabDef[] = [
  {
    id: 'gather',
    label: 'Gather',
    subtitle: 'Fields, Lua patterns, boosts, gather settings, and AI token weights',
    icon: <Flower2 size={18} />,
  },
  {
    id: 'collect',
    label: 'Collect',
    subtitle: 'Dispensers, bug run, quests, buffs, bosses, and Memory Match',
    icon: <Package size={18} />,
  },
  {
    id: 'planters',
    label: 'Planters',
    subtitle: 'Planter Studio timeline, nectar targets, 15-field matrix, and loot schedules',
    icon: <Sprout size={18} />,
  },
  {
    id: 'status',
    label: 'Status',
    subtitle: 'Session KPIs, honey and nectar charts, live logs, and Discord reports',
    icon: <Activity size={18} />,
  },
  {
    id: 'tools',
    label: 'Tools',
    subtitle: 'Auto-Jelly, field boosts, RBC, Tad Sync, hops, and the 7-slot hotbar',
    icon: <Wrench size={18} />,
  },
  {
    id: 'settings',
    label: 'Settings',
    subtitle: 'Macro safety, appearance, game, networking, presets, and about',
    icon: <SettingsIcon size={18} />,
  },
];

const OFFLINE_LOG_SAMPLES = [
  { level: 'info', source: 'gather', message: 'Candidate scored: Pop Star 4.32 × decays 0.94 × cluster 1.15 → 4.67.' },
  { level: 'info', source: 'vision', message: 'Frame detected: 6 candidates · smoothing window 2 · 33 ms.' },
  { level: 'debug', source: 'gather', message: 'Routing to nearest high-value token (12 studs).' },
  { level: 'info', source: 'planters', message: 'Planter tick: clay sunflower growing, 14.5 min remaining.' },
  { level: 'info', source: 'collect', message: 'Bug run queued: ladybug at clover field.' },
  { level: 'success', source: 'stats', message: 'Statistics snapshot updated (honey/hr trending up).' },
  { level: 'warn', source: 'watchdog', message: 'Action rate budget at 38% of 600/min window.' },
];

export function MainWindow() {
  const { rpc, setPath, status: ipcStatus, client } = useIpc();
  const { push } = useToast();
  const tab = usePathValue<string>('state.tab', 'gather');
  const engine = usePathValue<EngineState>('state.engine', {});
  const remoteSession = usePathValue<RemoteSession>('state.remote_session', {});
  const appearance = usePathValue<{ theme?: string }>('settings.appearance', {});
  const hotkeys = usePathValue<Record<string, string>>('settings.hotkeys', {});
  const enableKillSwitch = usePathValue<boolean>('settings.safety.enableKillSwitch', true);
  const engineStatus = typeof engine.status === 'string' ? engine.status : 'idle';
  const killSwitch = engine.kill_switch === true;
  const killHotkey = hotkeys.killSwitch ?? 'F8';
  const startHotkey = hotkeys.start ?? 'F1';
  const pauseHotkey = hotkeys.pause ?? 'F2';
  const stopHotkey = hotkeys.stop ?? 'F3';
  const activeTheme = appearance.theme ?? 'dark';

  const activeTab = (TABS.find((entry) => entry.id === tab) ?? TABS[0]) as TabDef;
  const [endingRemote, setEndingRemote] = useState(false);

  // Global hotkeys: kill switch always wins, other hotkeys ignored while typing.
  useEffect(() => {
    const handler = (event: KeyboardEvent) => {
      if (document.body.dataset.hotkeyRecording === 'true') return;
      const key = event.key.toLowerCase();
      const runAction = (action: () => Promise<unknown>, label: string) => {
        void action().catch((error: unknown) => {
          push(error instanceof Error ? error.message : `${label} failed`, 'error');
        });
      };
      if (key === killHotkey.toLowerCase() && enableKillSwitch && !event.repeat) {
        if (!killSwitch) {
          event.preventDefault();
          runAction(() => rpc('Control', 'KillSwitch'), 'Kill switch');
        }
        return;
      }
      const target = event.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT' ||
          target.isContentEditable)
      ) {
        return;
      }
      if (document.querySelector('.np-modal-backdrop')) return;
      if (event.repeat || event.ctrlKey || event.metaKey || event.altKey) return;
      if (key === startHotkey.toLowerCase()) {
        if (!killSwitch) {
          event.preventDefault();
          runAction(() => rpc('Control', 'Start'), 'Start');
        }
      } else if (key === pauseHotkey.toLowerCase()) {
        if (engineStatus === 'running') {
          event.preventDefault();
          runAction(() => rpc('Control', 'Pause'), 'Pause');
        }
      } else if (key === stopHotkey.toLowerCase()) {
        if (engineStatus === 'running' || engineStatus === 'paused') {
          event.preventDefault();
          runAction(() => rpc('Control', 'Stop'), 'Stop');
        }
      }
    };
    window.addEventListener('keydown', handler);
    return () => window.removeEventListener('keydown', handler);
  }, [
    rpc,
    push,
    killHotkey,
    startHotkey,
    pauseHotkey,
    stopHotkey,
    enableKillSwitch,
    killSwitch,
    engineStatus,
  ]);

  // Offline preview simulation: only ticks while a session is "running" offline.
  useEffect(() => {
    if (!ipcStatus.offline || engineStatus !== 'running') return undefined;
    const timer = setInterval(() => {
      const store = client.store;
      const session = store.getPath('statistics.session');
      if (session && typeof session === 'object') {
        const record = session as Record<string, unknown>;
        const honey = Number(record.honey ?? 0) + 380;
        const activeTimeSec = Number(record.activeTimeSec ?? 0) + 4;
        const baseRate = Number(record.honeyPerHour ?? 342_800);
        const nextRate = Math.max(150_000, Math.round(baseRate + (Math.random() * 6000 - 3000)));
        store.setPath('statistics.session', { ...record, honey, activeTimeSec, honeyPerHour: nextRate });
      }
      const currentEngine = store.getPath('state.engine');
      if (currentEngine && typeof currentEngine === 'object') {
        const record = currentEngine as Record<string, unknown>;
        store.setPath('state.engine.active_time_sec', Number(record.active_time_sec ?? 0) + 4);
      }
      for (const kind of ['planters', 'bugs', 'dispensers']) {
        const list = store.getPath(`state.dashboard.${kind}`);
        if (Array.isArray(list)) {
          let changed = false;
          const next = list.map((item) => {
            if (!item || typeof item !== 'object') return item;
            const entry = item as Record<string, unknown>;
            const remaining = Number(entry.remainingSec ?? 0);
            if (!entry.enabled || remaining <= 0) return entry;
            changed = true;
            return { ...entry, remainingSec: Math.max(0, remaining - 4) };
          });
          if (changed) store.setPath(`state.dashboard.${kind}`, next);
        }
      }
      const sample = OFFLINE_LOG_SAMPLES[Math.floor(Math.random() * OFFLINE_LOG_SAMPLES.length)];
      store.appendPath('state.logs', {
        id: `log-${Date.now().toString(36)}-${Math.floor(Math.random() * 1e4)}`,
        ts: new Date().toISOString(),
        level: sample.level,
        source: sample.source,
        message: sample.message,
      });
    }, 4000);
    return () => clearInterval(timer);
  }, [ipcStatus.offline, engineStatus, client]);

  const endRemoteSession = useCallback(async () => {
    setEndingRemote(true);
    try {
      await rpc('Relay', 'EndRemoteSession');
      push('Remote session ended.', 'success');
    } catch (error) {
      push(error instanceof Error ? error.message : 'Could not end remote session', 'error');
    } finally {
      setEndingRemote(false);
    }
  }, [rpc, push]);

  const toggleTheme = () => {
    setPath('settings.appearance.theme', activeTheme === 'dark' ? 'light' : 'dark');
  };

  return (
    <div className="np-app" data-window="main">
      <a className="np-skip-link" href="#np-main-content">
        Skip to main content
      </a>
      <aside className="np-sidebar" aria-label="Primary navigation">
        <div className="np-brand">
          <span className="np-brand-mark" aria-hidden="true">
            <svg viewBox="0 0 32 32" width="32" height="32" fill="none">
              <path
                d="M16 2.5 27.7 9.25v13.5L16 29.5 4.3 22.75V9.25L16 2.5Z"
                stroke="currentColor"
                strokeWidth="2.2"
                strokeLinejoin="round"
              />
              <path d="M16 10.2 21.9 13.6v6.8L16 23.8l-5.9-3.4v-6.8L16 10.2Z" fill="currentColor" opacity="0.9" />
            </svg>
          </span>
          <div className="np-brand-text">
            <span className="np-brand-name">NectarPilot</span>
            <span className="np-brand-version">v0.3.0</span>
          </div>
        </div>

        <nav className="np-nav" aria-label="Main tabs">
          {TABS.map((entry) => {
            const active = entry.id === activeTab.id;
            return (
              <button
                key={entry.id}
                type="button"
                className={`np-nav-item${active ? ' is-active' : ''}`}
                aria-current={active ? 'page' : undefined}
                data-testid={`nav-${entry.id}`}
                onClick={() => setPath('state.tab', entry.id)}
              >
                <span className="np-nav-icon" aria-hidden="true">
                  {entry.icon}
                </span>
                <span>{entry.label}</span>
              </button>
            );
          })}
        </nav>

        <div className="np-sidebar-secondary">
          <p className="np-sidebar-heading">Secondary windows</p>
          <a className="np-nav-link" href="?window=dashboard" target="_blank" rel="noopener noreferrer">
            <LayoutDashboard size={15} aria-hidden="true" /> Compact Dashboard
            <ExternalLink size={12} aria-hidden="true" className="np-ext-icon" />
          </a>
          <a className="np-nav-link" href="?window=relay" target="_blank" rel="noopener noreferrer">
            <Users size={15} aria-hidden="true" /> Squads &amp; Relay
            <ExternalLink size={12} aria-hidden="true" className="np-ext-icon" />
          </a>
          <a className="np-nav-link" href="?window=studio" target="_blank" rel="noopener noreferrer">
            <FlaskConical size={15} aria-hidden="true" /> Profile Studio
            <ExternalLink size={12} aria-hidden="true" className="np-ext-icon" />
          </a>
        </div>

        <div className="np-sidebar-footer">
          <div className="np-connection-block" data-testid="connection-pill" title={ipcStatus.detail}>
            {ipcStatus.offline ? (
              <span className="np-status-text is-honey">
                <span className="np-status-dot" aria-hidden="true" />
                Offline Preview (Dry-Run)
              </span>
            ) : ipcStatus.status === 'connecting' ? (
              <span className="np-status-text is-neutral">
                <span className="np-status-dot" aria-hidden="true" />
                Connecting…
              </span>
            ) : (
              <span className="np-status-text is-ok">
                <span className="np-status-dot" aria-hidden="true" />
                Live Loopback IPC
              </span>
            )}
            <span className="np-hint np-connection-detail">{ipcStatus.detail}</span>
          </div>
          <button
            type="button"
            className="np-btn np-btn-sm np-btn-ghost np-theme-toggle"
            onClick={toggleTheme}
            aria-label={`Switch to ${activeTheme === 'dark' ? 'light' : 'dark'} theme`}
          >
            {activeTheme === 'dark' ? <Sun size={14} aria-hidden="true" /> : <Moon size={14} aria-hidden="true" />}
            {activeTheme === 'dark' ? 'Light theme' : 'Dark theme'}
          </button>
        </div>
      </aside>

      <div className="np-main">
        <header className="np-topbar">
          <div className="np-topbar-row">
            <div className="np-topbar-title">
              <h1>{activeTab.label}</h1>
              <p>{activeTab.subtitle}</p>
            </div>
            <div className="np-topbar-shortcuts" aria-label="Quick window shortcuts">
              <a className="np-topbar-link" href="?window=dashboard" target="_blank" rel="noopener noreferrer" title="Compact Dashboard">
                <Monitor size={15} aria-hidden="true" /> <span>Dashboard</span>
              </a>
              <a className="np-topbar-link" href="?window=relay" target="_blank" rel="noopener noreferrer" title="Squads &amp; Relay Manager">
                <Users size={15} aria-hidden="true" /> <span>Relay</span>
              </a>
              <a className="np-topbar-link" href="?window=studio" target="_blank" rel="noopener noreferrer" title="Profile Studio &amp; Test Bench">
                <FlaskConical size={15} aria-hidden="true" /> <span>Studio</span>
              </a>
            </div>
          </div>
          <SafetyBar />
        </header>

        {remoteSession.active ? (
          <div
            className={`np-remote-banner${remoteSession.permission === 'control' ? ' is-control' : ''}`}
            role="status"
            data-testid="remote-banner"
          >
            <Radio size={16} aria-hidden="true" />
            <div className="np-remote-banner-text">
              <strong>{remoteSession.permission === 'control' ? 'Remote control active' : 'Remote viewing active'}</strong>
              <span>
                {remoteSession.guest || 'Guest'} · {remoteSession.permission === 'control' ? 'control scope' : 'view-only scope'}
                {remoteSession.since ? ` · since ${formatClock(remoteSession.since)}` : ''}
              </span>
            </div>
            <button
              type="button"
              className="np-btn np-btn-sm np-btn-danger"
              onClick={() => void endRemoteSession()}
              disabled={endingRemote}
            >
              {endingRemote ? 'Ending…' : 'End Session'}
            </button>
          </div>
        ) : null}

        <main className="np-content" id="np-main-content" tabIndex={-1}>
          {activeTab.id === 'gather' ? <GatherTab /> : null}
          {activeTab.id === 'collect' ? <CollectTab /> : null}
          {activeTab.id === 'planters' ? <PlantersTab /> : null}
          {activeTab.id === 'status' ? <StatusTab /> : null}
          {activeTab.id === 'tools' ? <ToolsTab /> : null}
          {activeTab.id === 'settings' ? <SettingsTab /> : null}
        </main>
      </div>
    </div>
  );
}
