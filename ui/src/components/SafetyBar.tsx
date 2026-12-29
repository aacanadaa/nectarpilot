import { useCallback, useState } from 'react';
import {
  Pause,
  Play,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
  Square,
  Zap,
} from 'lucide-react';
import { usePathValue } from '../lib/store';
import { useIpc } from '../lib/ipcContext';
import { useToast } from './Toast';
import { Badge } from './Badge';
import { Kbd } from './controls';

interface EngineState {
  status?: string;
  dry_run?: boolean;
  kill_switch?: boolean;
}

const STATUS_LABEL: Record<string, string> = {
  idle: 'Idle',
  running: 'Running',
  paused: 'Paused',
  stopped: 'Stopped',
  killed: 'Kill switch latched',
};

export function SafetyBar() {
  const { rpc, status: ipcStatus } = useIpc();
  const { push } = useToast();
  const engine = usePathValue<EngineState>('state.engine', {});
  const captureDryRun = usePathValue<boolean>('settings.capture.dryRun', true);
  const killHotkey = usePathValue<string>('settings.hotkeys.killSwitch', 'F8');
  const startHotkey = usePathValue<string>('settings.hotkeys.start', 'F1');
  const [busy, setBusy] = useState<string | null>(null);

  const engineStatus = typeof engine.status === 'string' ? engine.status : 'idle';
  const dryRun = captureDryRun !== false && engine.dry_run !== false;
  const killSwitch = engine.kill_switch === true;
  const running = engineStatus === 'running';
  const paused = engineStatus === 'paused';

  const run = useCallback(
    async (label: string, action: () => Promise<unknown>, successMessage?: string) => {
      if (busy) return;
      setBusy(label);
      try {
        await action();
        if (successMessage) push(successMessage, 'success');
      } catch (error) {
        push(error instanceof Error ? error.message : `Action failed: ${label}`, 'error');
      } finally {
        setBusy(null);
      }
    },
    [busy, push],
  );

  const onStart = () => run('start', () => rpc('Control', 'Start'), 'Session started.');
  const onPause = () => run('pause', () => rpc('Control', 'Pause'), 'Session paused.');
  const onStop = () => run('stop', () => rpc('Control', 'Stop'), 'Session stopped.');
  const onKill = () =>
    run('kill', () => rpc('Control', 'KillSwitch'), undefined);
  const onResetKill = () =>
    run('reset-kill', () => rpc('Control', 'ResetKillSwitch'), 'Kill switch reset. Engine is idle.');

  return (
    <div className="np-safety-bar" data-testid="safety-bar" role="region" aria-label="Safety and engine controls">
      <div className="np-safety-pills">
        {ipcStatus.offline ? (
          <Badge tone="honey" dot title={ipcStatus.detail} className="np-offline-pill">
            Offline Preview (Dry-Run)
          </Badge>
        ) : ipcStatus.status === 'connecting' ? (
          <Badge tone="neutral" dot title={ipcStatus.detail}>
            Connecting…
          </Badge>
        ) : (
          <Badge tone="ok" dot title={ipcStatus.detail}>
            Loopback IPC
          </Badge>
        )}

        <span data-testid="safety-pill">
          {dryRun ? (
            <Badge tone="ok" icon={<ShieldCheck size={13} />} title="Dry-run: observations only, no OS input is sent">
              Dry-Run
            </Badge>
          ) : (
            <Badge
              tone="danger"
              className="np-badge-solid-danger"
              icon={<ShieldAlert size={13} />}
              title="Live input is unlocked. Input will be sent to the game window."
            >
              LIVE INPUT
            </Badge>
          )}
        </span>

        <span
          className={`np-status-text ${running ? 'is-honey' : paused ? 'is-warn' : killSwitch ? 'is-danger' : 'is-neutral'}`}
          title="Engine state"
        >
          <span className="np-status-dot" aria-hidden="true" />
          <span data-testid="engine-status">{STATUS_LABEL[engineStatus] ?? engineStatus}</span>
        </span>

        {killSwitch ? (
          <Badge tone="danger" className="np-badge-solid-danger" icon={<Zap size={13} />}>
            Kill switch latched
          </Badge>
        ) : null}
      </div>

      <div className="np-safety-controls" role="group" aria-label="Engine controls">
        <button
          type="button"
          className="np-btn np-btn-primary"
          data-testid="start-btn"
          onClick={onStart}
          disabled={busy !== null || running || killSwitch}
          title={`Start (${startHotkey})`}
        >
          <Play size={15} aria-hidden="true" />
          Start
        </button>
        <button
          type="button"
          className="np-btn"
          data-testid="pause-btn"
          onClick={onPause}
          disabled={busy !== null || !running}
          title="Pause"
        >
          <Pause size={15} aria-hidden="true" />
          Pause
        </button>
        <button
          type="button"
          className="np-btn"
          data-testid="stop-btn"
          onClick={onStop}
          disabled={busy !== null || !(running || paused || killSwitch)}
          title="Stop"
        >
          <Square size={14} aria-hidden="true" />
          Stop
        </button>

        <span className="np-safety-divider" aria-hidden="true" />

        {killSwitch ? (
          <button
            type="button"
            className="np-btn np-btn-danger"
            data-testid="reset-kill-btn"
            onClick={onResetKill}
            disabled={busy !== null}
            title="Reset the latched kill switch"
          >
            <RotateCcw size={15} aria-hidden="true" />
            Reset Kill Switch
            <Kbd>{killHotkey}</Kbd>
          </button>
        ) : (
          <button
            type="button"
            className="np-btn np-btn-kill"
            data-testid="kill-switch-btn"
            onClick={onKill}
            disabled={busy !== null}
            title={`Immediately halt all automation (${killHotkey})`}
          >
            <Zap size={15} aria-hidden="true" />
            Kill Switch
            <Kbd>{killHotkey}</Kbd>
          </button>
        )}
      </div>
    </div>
  );
}
