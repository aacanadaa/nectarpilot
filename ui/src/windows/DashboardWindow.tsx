import { useState, type ReactNode } from 'react';
import {
  Activity,
  Bug,
  Check,
  Clock,
  Flower2,
  Gift,
  Hexagon,
  LayoutDashboard,
  ListChecks,
  Minus,
  Plus,
  Radio,
  ScrollText,
  Sprout,
  Timer,
} from 'lucide-react';
import { usePathValue } from '../lib/store';
import { useIpc } from '../lib/ipcContext';
import { useToast } from '../components/Toast';
import { SafetyBar } from '../components/SafetyBar';
import { Toggle } from '../components/Toggle';
import { ProgressBar } from '../components/controls';
import { NECTAR_TYPES } from '../lib/planters';
import { formatCompact, formatDuration, formatNumber } from '../lib/format';

interface TimerEntry {
  id: string;
  name: string;
  remainingSec?: number;
  totalSec?: number;
  enabled?: boolean;
  status?: string;
  field?: string;
}

interface QuestEntry {
  id: string;
  name: string;
  progress?: number;
  total?: number;
  active?: boolean;
  skipped?: boolean;
}

interface SessionStats {
  honey?: number;
  honeyPerHour?: number;
  sessionBestHoneyPerHour?: number;
  activeTimeSec?: number;
  nectarCollected?: number;
  tokensCollected?: number;
  uptimePct?: number;
}

interface RemoteSession {
  active?: boolean;
  guest?: string;
  permission?: string | null;
}

type TimerKind = 'planters' | 'bugs' | 'dispensers';

function statusClass(status: string | undefined): string {
  if (status === 'ready') return 'is-ok';
  if (status === 'growing') return 'is-blue';
  return 'is-neutral';
}

export function DashboardWindow() {
  const { rpc, setPath } = useIpc();
  const { push } = useToast();
  const [busy, setBusy] = useState<string | null>(null);

  const engine = usePathValue<{ status?: string; dry_run?: boolean }>('state.engine', {});
  const session = usePathValue<SessionStats>('statistics.session', {});
  const nectarCurrent = usePathValue<Record<string, number>>('planters.nectarCurrent', {});
  const nectarTargets = usePathValue<Record<string, number>>('planters.nectarTargets', {});
  const planters = usePathValue<TimerEntry[]>('state.dashboard.planters', []);
  const bugs = usePathValue<TimerEntry[]>('state.dashboard.bugs', []);
  const dispensers = usePathValue<TimerEntry[]>('state.dashboard.dispensers', []);
  const quests = usePathValue<QuestEntry[]>('state.dashboard.quests', []);
  const remoteSession = usePathValue<RemoteSession>('state.remote_session', {});
  const gatherEnabled = usePathValue<boolean>('settings.gather.aiEnabled', true);
  const plantersEnabled = usePathValue<boolean>('planters.enabled', true);
  const questAutoTurnIn = usePathValue<boolean>('settings.collect.quests.autoTurnIn', true);

  const run = async (key: string, action: () => Promise<unknown>, message?: string) => {
    if (busy) return;
    setBusy(key);
    try {
      await action();
      if (message) push(message, 'success');
    } catch (error) {
      push(error instanceof Error ? error.message : 'Dashboard action failed', 'error');
    } finally {
      setBusy(null);
    }
  };

  const adjustTimer = (kind: TimerKind, id: string, deltaSec: number) =>
    run(`adj-${kind}-${id}`, () => rpc('Dashboard', 'AdjustTimer', { kind, id, deltaSec }));

  const markTimer = (kind: TimerKind, id: string, name: string) =>
    run(`mark-${kind}-${id}`, () => rpc('Dashboard', 'MarkTimer', { kind, id }), `${name} marked ready.`);

  const setTimerEnabled = (kind: TimerKind, id: string, enabled: boolean) =>
    run(`en-${kind}-${id}`, () => rpc('Dashboard', 'SetTimerEnabled', { kind, id, enabled }));

  const skipQuest = (id: string, name: string) =>
    run(`skip-${id}`, () => rpc('Dashboard', 'SkipQuest', { id }), `Quest skipped: ${name}.`);

  const endRemote = () =>
    run('end-remote', () => rpc('Relay', 'EndRemoteSession'), 'Remote session ended.');

  const renderTimerRows = (kind: TimerKind, list: TimerEntry[], icon: ReactNode) => (
    <ul className="np-dash-timer-list">
      {list.map((entry) => {
        const remaining = Math.max(0, entry.remainingSec ?? 0);
        const total = Math.max(1, entry.totalSec ?? 1);
        const progress = Math.max(0, Math.min(100, ((total - remaining) / total) * 100));
        const ready = remaining <= 0;
        return (
          <li key={entry.id} className={`np-dash-timer${ready ? ' is-ready' : ''}`}>
            <div className="np-dash-timer-main">
              <span className="np-dash-timer-icon" aria-hidden="true">
                {icon}
              </span>
              <div className="np-dash-timer-text">
                <span className="np-dash-timer-name">
                  {entry.name}
                  {entry.field ? <span className="np-hint"> · {entry.field}</span> : null}
                </span>
                <ProgressBar
                  value={progress}
                  max={100}
                  tone={ready ? 'ok' : 'honey'}
                  size="sm"
                  label={`${entry.name} progress`}
                />
              </div>
            </div>
            <div className="np-dash-timer-side">
              <span className="np-dash-countdown" title={ready ? 'Ready' : `${remaining}s remaining`}>
                {ready ? 'Ready' : formatDuration(remaining)}
              </span>
              {kind === 'planters' ? (
                <span className={`np-status-text ${statusClass(entry.status)}`}>
                  <span className="np-status-dot" aria-hidden="true" />
                  {entry.status ?? 'idle'}
                </span>
              ) : null}
              <span className="np-dash-timer-actions">
                {kind !== 'dispensers' ? (
                  <>
                    <button
                      type="button"
                      className="np-icon-btn np-icon-btn-sm"
                      aria-label={`Subtract 5 minutes from ${entry.name}`}
                      title="−5 min"
                      disabled={busy !== null}
                      onClick={() => void adjustTimer(kind, entry.id, -300)}
                    >
                      <Minus size={12} aria-hidden="true" />
                    </button>
                    <button
                      type="button"
                      className="np-icon-btn np-icon-btn-sm"
                      aria-label={`Add 5 minutes to ${entry.name}`}
                      title="+5 min"
                      disabled={busy !== null}
                      onClick={() => void adjustTimer(kind, entry.id, 300)}
                    >
                      <Plus size={12} aria-hidden="true" />
                    </button>
                  </>
                ) : null}
                <button
                  type="button"
                  className="np-btn np-btn-sm"
                  onClick={() => void markTimer(kind, entry.id, entry.name)}
                  disabled={busy !== null || ready}
                  title="Mark this timer ready"
                >
                  <Check size={12} aria-hidden="true" />
                  Ready
                </button>
                {kind !== 'planters' ? (
                  <button
                    type="button"
                    className={`np-mini-toggle${entry.enabled ? ' is-on' : ''}`}
                    role="switch"
                    aria-checked={Boolean(entry.enabled)}
                    aria-label={`Toggle ${entry.name}`}
                    onClick={() => void setTimerEnabled(kind, entry.id, !entry.enabled)}
                    disabled={busy !== null}
                  >
                    <span aria-hidden="true" />
                  </button>
                ) : null}
              </span>
            </div>
          </li>
        );
      })}
    </ul>
  );

  return (
    <div className="np-window np-dashboard-window" data-window="dashboard">
      <header className="np-window-header">
        <div className="np-window-title">
          <span className="np-brand-mark np-brand-mark-sm" aria-hidden="true">
            <svg viewBox="0 0 32 32" width="26" height="26" fill="none">
              <path
                d="M16 2.5 27.7 9.25v13.5L16 29.5 4.3 22.75V9.25L16 2.5Z"
                stroke="currentColor"
                strokeWidth="2.2"
                strokeLinejoin="round"
              />
              <path d="M16 10.2 21.9 13.6v6.8L16 23.8l-5.9-3.4v-6.8L16 10.2Z" fill="currentColor" opacity="0.9" />
            </svg>
          </span>
          <div>
            <h1 className="np-window-heading">Compact Dashboard</h1>
            <p className="np-window-subtitle">Live session overview and quick controls</p>
          </div>
        </div>
        <a className="np-btn np-btn-sm" href="./" target="_blank" rel="noopener noreferrer">
          <LayoutDashboard size={14} aria-hidden="true" />
          Open Main Window
        </a>
      </header>

      <SafetyBar />

      {remoteSession.active ? (
        <div className="np-remote-banner" role="status">
          <Radio size={16} aria-hidden="true" />
          <div className="np-remote-banner-text">
            <strong>
              {remoteSession.permission === 'control' ? 'Remote control active' : 'Remote viewing active'}
            </strong>
            <span>
              {remoteSession.guest || 'Guest'} · {remoteSession.permission ?? 'view'} scope
            </span>
          </div>
          <button type="button" className="np-btn np-btn-sm np-btn-danger" onClick={() => void endRemote()} disabled={busy !== null}>
            End Session
          </button>
        </div>
      ) : null}

      <div className="np-dash-kpis">
        <div className="np-dash-kpi np-dash-kpi-hero">
          <span className="np-dash-kpi-label">
            <Hexagon size={14} aria-hidden="true" /> Honey / hour
          </span>
          <span className="np-dash-kpi-value">{formatCompact(session.honeyPerHour ?? 0)}</span>
          <span className="np-dash-kpi-hint">Best {formatCompact(session.sessionBestHoneyPerHour ?? 0)}/hr</span>
        </div>
        <div className="np-dash-kpi">
          <span className="np-dash-kpi-label">Total honey</span>
          <span className="np-dash-kpi-value">{formatNumber(session.honey ?? 0)}</span>
          <span className="np-dash-kpi-hint">{formatNumber(session.tokensCollected ?? 0)} tokens</span>
        </div>
        <div className="np-dash-kpi">
          <span className="np-dash-kpi-label">
            <Clock size={14} aria-hidden="true" /> Active time
          </span>
          <span className="np-dash-kpi-value">{formatDuration(session.activeTimeSec ?? 0)}</span>
          <span className="np-dash-kpi-hint">Uptime {session.uptimePct ?? 0}%</span>
        </div>
        <div className="np-dash-kpi">
          <span className="np-dash-kpi-label">
            <Activity size={14} aria-hidden="true" /> Engine
          </span>
          <span className="np-dash-kpi-value np-dash-kpi-status">{engine.status ?? 'idle'}</span>
          <span className="np-dash-kpi-hint">
            {engine.dry_run !== false ? 'Dry-run · no OS input' : 'LIVE INPUT UNLOCKED'}
          </span>
        </div>
      </div>

      <div className="np-dash-grid">
        <section className="np-card np-dash-card" aria-label="Nectar progress">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <Sprout size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Nectar progress</h2>
                <p className="np-card-subtitle">Current levels against Planter Studio targets</p>
              </div>
            </div>
          </header>
          <div className="np-card-body">
            <ul className="np-nectar-compact-list">
              {NECTAR_TYPES.map((nectar) => {
                const current = nectarCurrent?.[nectar.id] ?? 0;
                const target = nectarTargets?.[nectar.id] ?? 0;
                return (
                  <li key={nectar.id} className="np-nectar-compact-row">
                    <div className="np-nectar-compact-head">
                      <span className="np-nectar-name">
                        <span className="np-nectar-dot" style={{ background: nectar.color }} aria-hidden="true" />
                        {nectar.label}
                      </span>
                      <span className="np-nectar-compact-values">
                        <strong>{current}%</strong>
                        <span className="np-hint">target {target}%</span>
                      </span>
                    </div>
                    <div className="np-nectar-bar-wrap">
                      <ProgressBar
                        value={current}
                        max={100}
                        color={nectar.color}
                        size="lg"
                        label={`${nectar.label} nectar ${current}% of target ${target}%`}
                      />
                      <span className="np-nectar-target-marker" style={{ left: `${Math.min(100, target)}%` }} title={`Target ${target}%`} />
                    </div>
                  </li>
                );
              })}
            </ul>
          </div>
        </section>

        <section className="np-card np-dash-card" aria-label="Quick toggles">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <Timer size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Quick toggles</h2>
                <p className="np-card-subtitle">Common automation switches</p>
              </div>
            </div>
          </header>
          <div className="np-card-body">
            <div className="np-toggle-stack">
              <Toggle
                label="AI Gather"
                description="Weighted token scoring and movement"
                checked={gatherEnabled}
                onChange={(checked) => setPath('settings.gather.aiEnabled', checked)}
              />
              <Toggle
                label="Planter automation"
                description="Plant, harvest, and loot checks"
                checked={plantersEnabled}
                onChange={(checked) => setPath('planters.enabled', checked)}
              />
              <Toggle
                label="Quest auto turn-in"
                description="Turn in completed quest bears"
                checked={questAutoTurnIn}
                onChange={(checked) => setPath('settings.collect.quests.autoTurnIn', checked)}
              />
            </div>
            <div className="np-dash-links">
              <a className="np-btn np-btn-sm" href="?window=relay" target="_blank" rel="noopener noreferrer">
                Relay Manager
              </a>
              <a className="np-btn np-btn-sm" href="?window=studio" target="_blank" rel="noopener noreferrer">
                Profile Studio
              </a>
            </div>
          </div>
        </section>

        <section className="np-card np-dash-card" aria-label="Planter countdowns">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <Flower2 size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Planters</h2>
                <p className="np-card-subtitle">Harvest timers and disconnect watch</p>
              </div>
            </div>
            <span className="np-meta-text">{planters.filter((entry) => (entry.remainingSec ?? 0) <= 0).length} ready</span>
          </header>
          <div className="np-card-body">{renderTimerRows('planters', planters, <Sprout size={14} />)}</div>
        </section>

        <section className="np-card np-dash-card" aria-label="Bug run timers">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <Bug size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Bug run</h2>
                <p className="np-card-subtitle">Six bug spawn timers</p>
              </div>
            </div>
            <span className="np-meta-text">{bugs.filter((entry) => entry.enabled).length} enabled</span>
          </header>
          <div className="np-card-body">{renderTimerRows('bugs', bugs, <Bug size={14} />)}</div>
        </section>

        <section className="np-card np-dash-card" aria-label="Dispenser timers">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <Gift size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Dispensers</h2>
                <p className="np-card-subtitle">Fruits, passes, and Beesmas timers</p>
              </div>
            </div>
          </header>
          <div className="np-card-body">{renderTimerRows('dispensers', dispensers, <Gift size={14} />)}</div>
        </section>

        <section className="np-card np-dash-card" aria-label="Quest progress">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <ScrollText size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Quests</h2>
                <p className="np-card-subtitle">Eight quest bears with per-bear skip controls</p>
              </div>
            </div>
            <span className="np-meta-text">{quests.filter((entry) => entry.active).length} active</span>
          </header>
          <div className="np-card-body">
            <ul className="np-dash-quest-list">
              {quests.map((quest) => {
                const progress = Math.max(0, Math.min(100, ((quest.progress ?? 0) / Math.max(1, quest.total ?? 5)) * 100));
                return (
                  <li key={quest.id} className={`np-dash-quest${quest.skipped ? ' is-skipped' : ''}`}>
                    <div className="np-dash-quest-main">
                      <span className="np-dash-quest-name">
                        <ListChecks size={13} aria-hidden="true" /> {quest.name}
                      </span>
                      <div className="np-dash-quest-progress">
                        <ProgressBar
                          value={progress}
                          max={100}
                          tone={quest.skipped ? 'danger' : quest.active ? 'honey' : 'blue'}
                          size="sm"
                          label={`${quest.name} quest progress`}
                        />
                        <span className="np-hint">
                          {quest.progress ?? 0}/{quest.total ?? 5}
                        </span>
                      </div>
                    </div>
                    <div className="np-dash-quest-actions">
                      {quest.skipped ? (
                        <span className="np-status-text is-warn">Skipped</span>
                      ) : quest.active ? (
                        <span className="np-status-text is-ok">Active</span>
                      ) : (
                        <span className="np-status-text is-neutral">Idle</span>
                      )}
                      <button
                        type="button"
                        className="np-btn np-btn-sm"
                        disabled={busy !== null || quest.skipped || !quest.active}
                        onClick={() => void skipQuest(quest.id, quest.name)}
                      >
                        Skip
                      </button>
                    </div>
                  </li>
                );
              })}
            </ul>
          </div>
        </section>
      </div>
    </div>
  );
}
