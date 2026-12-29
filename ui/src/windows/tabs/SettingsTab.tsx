import { useEffect, useState, type FormEvent, type ReactNode } from 'react';
import {
  AlertTriangle,
  Check,
  Copy,
  Download,
  Eye,
  EyeOff,
  FileJson,
  Gamepad2,
  Info,
  Keyboard,
  KeyRound,
  Lock,
  Monitor,
  Moon,
  Network,
  Package,
  Palette,
  Pencil,
  Plus,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Sun,
  Trash2,
  Upload,
} from 'lucide-react';
import { Card } from '../../components/Card';
import { Badge } from '../../components/Badge';
import { Toggle } from '../../components/Toggle';
import { Slider } from '../../components/Slider';
import { Tabs } from '../../components/Tabs';
import { Modal } from '../../components/Modal';
import { Segmented, Field, Select, TextInput, NumberInput, Kbd } from '../../components/controls';
import { usePathValue } from '../../lib/store';
import { useIpc } from '../../lib/ipcContext';
import { useToast } from '../../components/Toast';
import { redactText } from '../../lib/redact';
import { formatDateTime, formatPercent, timeAgo } from '../../lib/format';

type SettingsSection = 'macro' | 'appearance' | 'game' | 'networking' | 'presets' | 'about';

interface Hotkeys {
  start?: string;
  pause?: string;
  stop?: string;
  killSwitch?: string;
  captureMode?: string;
}

interface RemoteRequest {
  id: string;
  guest: string;
  scope: 'view' | 'control';
  ip: string;
  requestedAt: string;
}

interface RemoteAuditEntry {
  id: string;
  ts: string;
  actor: string;
  action: string;
  detail: string;
}

interface RemoteSession {
  active?: boolean;
  permission?: 'view' | 'control' | null;
  guest?: string;
  since?: string | null;
}

interface PresetEntry {
  name?: string;
  description?: string;
  updatedAt?: string;
  config?: Record<string, unknown>;
}

const SECTIONS: { id: SettingsSection; label: string; icon: ReactNode }[] = [
  { id: 'macro', label: 'Macro', icon: <Keyboard size={14} /> },
  { id: 'appearance', label: 'Appearance', icon: <Palette size={14} /> },
  { id: 'game', label: 'Game', icon: <Gamepad2 size={14} /> },
  { id: 'networking', label: 'Networking', icon: <Network size={14} /> },
  { id: 'presets', label: 'Presets', icon: <Package size={14} /> },
  { id: 'about', label: 'About', icon: <Info size={14} /> },
];

const HOTKEY_FIELDS: { key: keyof Hotkeys; label: string; description: string }[] = [
  { key: 'start', label: 'Start session', description: 'Begin automation (dry-run respected)' },
  { key: 'pause', label: 'Pause session', description: 'Suspend actions without stopping' },
  { key: 'stop', label: 'Stop session', description: 'Stop automation and release keys' },
  { key: 'killSwitch', label: 'Kill switch', description: 'Immediately halt all input (always available)' },
];

const CAPTURE_MODES = [
  { value: 'auto', label: 'Auto (next key press)' },
  { value: 'raw_input', label: 'Raw input listener' },
  { value: 'window_focused', label: 'Only when game window focused' },
];

const CAPTURE_BACKENDS = [
  { value: 'auto', label: 'Auto (recommend WGC)' },
  { value: 'mock', label: 'Mock / synthetic frames' },
  { value: 'windows', label: 'Windows platform backend' },
];

const LOG_LEVELS = [
  { value: 'trace', label: 'Trace' },
  { value: 'debug', label: 'Debug' },
  { value: 'info', label: 'Info' },
  { value: 'warn', label: 'Warn' },
  { value: 'error', label: 'Error' },
];

const THEME_OPTIONS = [
  { value: 'dark', label: 'Dark', icon: <Moon size={13} /> },
  { value: 'light', label: 'Light', icon: <Sun size={13} /> },
  { value: 'system', label: 'System', icon: <Monitor size={13} /> },
] as const;

const ACCENTS: { id: string; label: string; color: string }[] = [
  { id: 'amber', label: 'Wildflower Honey', color: '#e5a123' },
  { id: 'rose', label: 'Buckwheat Amber', color: '#d97c3e' },
  { id: 'teal', label: 'Comb Sage', color: '#6fb07f' },
  { id: 'violet', label: 'Clover Blue', color: '#68a0c4' },
];

const MOVEMENT_PROFILES = [
  { value: 'balanced', label: 'Balanced' },
  { value: 'eco', label: 'Eco' },
  { value: 'ultra', label: 'Ultra' },
];
const ROUTING_MODES = [
  { value: 'nearest', label: 'Nearest field' },
  { value: 'weighted', label: 'Weighted by score' },
  { value: 'round_robin', label: 'Round robin' },
];
const HIVE_CLAIM_METHODS = [
  { value: 'detect', label: 'Detect hive slot' },
  { value: 'join_any', label: 'Join any open slot' },
  { value: 'manual', label: 'Manual selection' },
];
const RELAY_MODES = [
  { value: 'internal', label: 'Internal' },
  { value: 'local', label: 'Local TCP' },
  { value: 'self_hosted', label: 'Self-hosted' },
];
const JOIN_POLICIES = [
  { value: 'approval', label: 'Approval required' },
  { value: 'open', label: 'Open (squad code only)' },
  { value: 'trusted_only', label: 'Trusted identities only' },
];
const DEFAULT_HOTKEYS: Hotkeys = { start: 'F1', pause: 'F2', stop: 'F3', killSwitch: 'F8' };

function normalizeKey(event: globalThis.KeyboardEvent): string {
  if (event.key === ' ') return 'Space';
  if (event.key.length === 1) return event.key.toUpperCase();
  return event.key;
}

export function SettingsTab() {
  const [section, setSection] = useState<SettingsSection>('macro');
  return (
    <div className="np-tab-content">
      <Tabs
        ariaLabel="Settings sections"
        variant="pill"
        tabs={SECTIONS}
        active={section}
        onChange={setSection}
        className="np-settings-tabs"
      />
      <div role="tabpanel" aria-label={SECTIONS.find((entry) => entry.id === section)?.label}>
        {section === 'macro' ? <MacroPanel /> : null}
        {section === 'appearance' ? <AppearancePanel /> : null}
        {section === 'game' ? <GamePanel /> : null}
        {section === 'networking' ? <NetworkingPanel /> : null}
        {section === 'presets' ? <PresetsPanel /> : null}
        {section === 'about' ? <AboutPanel /> : null}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Macro
// ---------------------------------------------------------------------------

function MacroPanel() {
  const { rpc, setPath } = useIpc();
  const { push } = useToast();
  const hotkeys = usePathValue<Hotkeys>('settings.hotkeys', {});
  const capture = usePathValue<Record<string, unknown>>('settings.capture', {});
  const safety = usePathValue<Record<string, unknown>>('settings.safety', {});
  const diagnostics = usePathValue<Record<string, unknown>>('settings.diagnostics', {});
  const [rebinding, setRebinding] = useState<keyof Hotkeys | null>(null);
  const [unlockOpen, setUnlockOpen] = useState(false);
  const [resetOpen, setResetOpen] = useState(false);
  const [diagPreview, setDiagPreview] = useState<string | null>(null);
  const [diagBusy, setDiagBusy] = useState(false);

  const dryRun = capture.dryRun !== false;
  const killSwitchHotkey = hotkeys.killSwitch ?? 'F8';

  useEffect(() => {
    if (!rebinding) return undefined;
    document.body.dataset.hotkeyRecording = 'true';
    const handler = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === 'Escape') {
        setRebinding(null);
        return;
      }
      const key = normalizeKey(event);
      setPath(`settings.hotkeys.${rebinding}`, key);
      push(`${String(rebinding)} hotkey set to ${key}.`, 'success');
      setRebinding(null);
    };
    window.addEventListener('keydown', handler, true);
    return () => {
      window.removeEventListener('keydown', handler, true);
      delete document.body.dataset.hotkeyRecording;
    };
  }, [rebinding, setPath, push]);

  const resetHotkeys = () => {
    setPath('settings.hotkeys.start', DEFAULT_HOTKEYS.start);
    setPath('settings.hotkeys.pause', DEFAULT_HOTKEYS.pause);
    setPath('settings.hotkeys.stop', DEFAULT_HOTKEYS.stop);
    setPath('settings.hotkeys.killSwitch', DEFAULT_HOTKEYS.killSwitch);
    push('Hotkeys reset to defaults.', 'info');
  };

  const restoreDryRun = () => {
    setPath('settings.capture.dryRun', true);
    setPath('settings.safety.liveInputUnlocked', false);
    setPath('state.engine.dry_run', true);
    push('Dry-run restored. No OS input will be sent.', 'success');
  };

  const confirmUnlock = () => {
    setPath('settings.capture.dryRun', false);
    setPath('settings.safety.liveInputUnlocked', true);
    setPath('state.engine.dry_run', false);
    setUnlockOpen(false);
    push('Live input unlocked. Kill switch is armed and always available.', 'warn');
  };

  const exportDiagnostics = async () => {
    setDiagBusy(true);
    try {
      const result = await rpc<string>('System', 'ExportDiagnostics');
      setDiagPreview(redactText(typeof result === 'string' ? result : JSON.stringify(result, null, 2)));
      push('Diagnostics bundle generated with secrets redacted.', 'success');
    } catch (error) {
      push(error instanceof Error ? error.message : 'Could not export diagnostics', 'error');
    } finally {
      setDiagBusy(false);
    }
  };

  const copyDiagnostics = async () => {
    if (!diagPreview) return;
    try {
      await navigator.clipboard?.writeText(diagPreview);
      push('Diagnostics copied to clipboard.', 'success');
    } catch {
      push('Clipboard unavailable in this context.', 'warn');
    }
  };

  const confirmReset = async () => {
    try {
      await rpc('System', 'ResetSettings');
      setResetOpen(false);
      push('Settings reset to defaults (presets preserved).', 'success');
    } catch (error) {
      push(error instanceof Error ? error.message : 'Could not reset settings', 'error');
    }
  };

  return (
    <div className="np-grid np-grid-2">
      {!dryRun ? (
        <div className="np-alert np-alert-danger np-span-full" role="alert">
          <ShieldAlert size={18} aria-hidden="true" />
          <div>
            <strong>Live input is unlocked.</strong> OS input events can be sent while a session is running. The{' '}
            <Kbd>{killSwitchHotkey}</Kbd> kill switch remains armed at all times.
          </div>
          <button type="button" className="np-btn np-btn-sm np-btn-primary" onClick={restoreDryRun}>
            Return to dry-run
          </button>
        </div>
      ) : null}

      <Card
        title="Hotkeys & capture mode"
        subtitle="Global hotkeys stay active while the game window is focused."
        icon={<Keyboard size={18} />}
        actions={
          <span className="np-status-text is-ok">
            <Lock size={13} aria-hidden="true" />
            Kill switch always armed
          </span>
        }
      >
        <div className="np-hotkey-list">
          {HOTKEY_FIELDS.map((field) => {
            const value = hotkeys[field.key] ?? DEFAULT_HOTKEYS[field.key] ?? '—';
            const isRecording = rebinding === field.key;
            return (
              <div key={field.key} className="np-hotkey-row">
                <div className="np-hotkey-text">
                  <span className="np-hotkey-label">{field.label}</span>
                  <span className="np-hint">{field.description}</span>
                </div>
                <Kbd>{isRecording ? 'Press a key…' : value}</Kbd>
                <button
                  type="button"
                  className={`np-btn np-btn-sm${isRecording ? ' np-btn-primary' : ''}`}
                  onClick={() => setRebinding(isRecording ? null : field.key)}
                  aria-label={`Rebind ${field.label}`}
                >
                  {isRecording ? 'Cancel' : 'Rebind'}
                </button>
              </div>
            );
          })}
        </div>
        <div className="np-inline-actions">
          <button type="button" className="np-btn np-btn-sm" onClick={resetHotkeys}>
            <RefreshCw size={13} aria-hidden="true" />
            Reset defaults
          </button>
          <span className="np-hint">
            Press <Kbd>Esc</Kbd> to cancel key capture.
          </span>
        </div>
        <Field label="Hotkey capture mode">
          <Select
            aria-label="Hotkey capture mode"
            value={hotkeys.captureMode ?? 'auto'}
            onChange={(value) => setPath('settings.hotkeys.captureMode', value)}
            options={CAPTURE_MODES}
          />
        </Field>
      </Card>

      <Card
        title="Capture & safety"
        subtitle="Dry-run is the default. Live input requires an explicit unlock."
        icon={<ShieldCheck size={18} />}
        actions={
          dryRun ? (
            <Badge tone="ok" icon={<ShieldCheck size={13} />}>
              Dry-Run
            </Badge>
          ) : (
            <Badge tone="danger" className="np-badge-solid-danger">
              LIVE INPUT
            </Badge>
          )
        }
      >
        <div className={`np-dryrun-box${dryRun ? '' : ' is-live'}`}>
          <Toggle
            label="Dry-run capture"
            description="Observe the game and plan actions without sending any OS input."
            checked={dryRun}
            onChange={(checked) => {
              if (checked) restoreDryRun();
              else setUnlockOpen(true);
            }}
          />
          {!dryRun ? (
            <p className="np-hint">
              Unlocked at your request. Toggle dry-run back on or press <Kbd>{killSwitchHotkey}</Kbd> to halt immediately.
            </p>
          ) : null}
        </div>
        <div className="np-form-grid np-form-grid-2">
          <Field label="Capture backend">
            <Select
              aria-label="Capture backend"
              value={String(capture.backend ?? 'auto')}
              onChange={(value) => setPath('settings.capture.backend', value)}
              options={CAPTURE_BACKENDS}
            />
          </Field>
          <Slider
            label="Target FPS"
            value={Number(capture.targetFps ?? 30)}
            min={10}
            max={60}
            step={1}
            onChange={(value) => setPath('settings.capture.targetFps', value)}
          />
          <Slider
            label="Detection FPS"
            value={Number(capture.detectionFps ?? 10)}
            min={5}
            max={30}
            step={1}
            onChange={(value) => setPath('settings.capture.detectionFps', value)}
          />
          <Toggle
            label="Allow window capture fallback"
            description="Fall back to PrintWindow/BitBlt when GPU capture fails"
            checked={capture.allowWindowCaptureFallback !== false}
            onChange={(checked) => setPath('settings.capture.allowWindowCaptureFallback', checked)}
          />
        </div>
      </Card>

      <Card title="Watchdogs" subtitle="Rate budgets and watchdog guards that stop runaway automation." icon={<ShieldCheck size={18} />}>
        <div className="np-form-grid np-form-grid-2">
          <Slider
            label="Max consecutive errors"
            value={Number(safety.maxConsecutiveErrors ?? 5)}
            min={1}
            max={20}
            step={1}
            onChange={(value) => setPath('settings.safety.maxConsecutiveErrors', value)}
          />
          <Slider
            label="Max actions per minute"
            value={Number(safety.maxActionsPerMinute ?? 600)}
            min={60}
            max={1200}
            step={30}
            onChange={(value) => setPath('settings.safety.maxActionsPerMinute', value)}
          />
          <Slider
            label="Launch deadlock timeout"
            value={Number(safety.launchDeadlockMinutes ?? 30)}
            min={5}
            max={120}
            step={5}
            unit="min"
            onChange={(value) => setPath('settings.safety.launchDeadlockMinutes', value)}
          />
          <Slider
            label="Stall timeout"
            value={Number(safety.stallTimeoutSecs ?? 30)}
            min={5}
            max={120}
            step={5}
            unit="s"
            onChange={(value) => setPath('settings.safety.stallTimeoutSecs', value)}
          />
        </div>
        <div className="np-toggle-stack">
          <Toggle
            label="Enable kill switch"
            description={`Global hotkey (${killSwitchHotkey}) halts all input instantly`}
            checked={safety.enableKillSwitch !== false}
            onChange={(checked) => setPath('settings.safety.enableKillSwitch', checked)}
          />
          <Toggle
            label="Dry-run default for new sessions"
            description="Default safety posture stored in configuration"
            checked={safety.dryRunDefault !== false}
            onChange={(checked) => {
              setPath('settings.safety.dryRunDefault', checked);
              if (checked) restoreDryRun();
            }}
          />
        </div>
      </Card>

      <Card
        title="Diagnostics"
        subtitle="Logging controls and redacted diagnostic export."
        icon={<FileJson size={18} />}
        actions={<span className="np-status-text is-ok">Secrets redacted</span>}
      >
        <div className="np-form-grid np-form-grid-2">
          <Field label="Log level">
            <Select
              aria-label="Log level"
              value={String(diagnostics.logLevel ?? 'info')}
              onChange={(value) => setPath('settings.diagnostics.logLevel', value)}
              options={LOG_LEVELS}
            />
          </Field>
        </div>
        <div className="np-toggle-stack">
          <Toggle
            label="Screenshots on detection miss"
            description="Save a debug frame when detection confidence is low"
            checked={Boolean(diagnostics.screenshotsOnMiss)}
            onChange={(checked) => setPath('settings.diagnostics.screenshotsOnMiss', checked)}
          />
          <Toggle
            label="Save quest debug frames"
            description="Capture frames while reading quest scrolls"
            checked={Boolean(diagnostics.saveQuestDebugFrames)}
            onChange={(checked) => setPath('settings.diagnostics.saveQuestDebugFrames', checked)}
          />
          <Toggle
            label="Enable capture tracing"
            description="Verbose capture pipeline timing (high volume)"
            checked={Boolean(diagnostics.captureTrace)}
            onChange={(checked) => setPath('settings.diagnostics.captureTrace', checked)}
          />
        </div>
        <div className="np-inline-actions">
          <button type="button" className="np-btn np-btn-primary" onClick={() => void exportDiagnostics()} disabled={diagBusy}>
            <Download size={14} aria-hidden="true" />
            {diagBusy ? 'Exporting…' : 'Export diagnostics'}
          </button>
          {diagPreview ? (
            <button type="button" className="np-btn" onClick={() => void copyDiagnostics()}>
              <Copy size={14} aria-hidden="true" />
              Copy JSON
            </button>
          ) : null}
          <button type="button" className="np-btn np-btn-ghost" onClick={() => setResetOpen(true)}>
            Reset settings
          </button>
        </div>
        {diagPreview ? (
          <pre className="np-code-block np-diag-preview" data-testid="diagnostics-preview">
            {diagPreview}
          </pre>
        ) : (
          <p className="np-hint">
            Diagnostics include app version, engine state, settings, and recent logs. Discord tokens, webhook URLs,
            private server links, and bearer tokens are replaced with <code>[REDACTED]</code>.
          </p>
        )}
      </Card>

      <Modal
        open={unlockOpen}
        title="Unlock live input?"
        onClose={() => setUnlockOpen(false)}
        icon={<ShieldAlert size={18} />}
        size="sm"
        footer={
          <>
            <button type="button" className="np-btn" onClick={() => setUnlockOpen(false)}>
              Stay in dry-run
            </button>
            <button type="button" className="np-btn np-btn-danger" onClick={confirmUnlock}>
              I understand — unlock live input
            </button>
          </>
        }
      >
        <p>
          Live input sends real mouse and keyboard events to the game window. Only continue if you understand the
          risks and have read the safety guidance.
        </p>
        <ul className="np-bullet-list">
          <li>
            Dry-run is the default; nothing is sent until you start a session.
          </li>
          <li>
            The <Kbd>{killSwitchHotkey}</Kbd> kill switch stays armed and halts all input immediately.
          </li>
          <li>Action rate budgets and watchdogs remain enforced.</li>
        </ul>
      </Modal>

      <Modal
        open={resetOpen}
        title="Reset settings to defaults?"
        onClose={() => setResetOpen(false)}
        icon={<AlertTriangle size={18} />}
        size="sm"
        footer={
          <>
            <button type="button" className="np-btn" onClick={() => setResetOpen(false)}>
              Cancel
            </button>
            <button type="button" className="np-btn np-btn-danger" onClick={() => void confirmReset()}>
              Reset settings
            </button>
          </>
        }
      >
        <p>
          All settings return to their safe defaults (dry-run on, remote off, telemetry off). Saved presets are
          preserved.
        </p>
      </Modal>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Appearance
// ---------------------------------------------------------------------------

function AppearancePanel() {
  const { setPath } = useIpc();
  const appearance = usePathValue<Record<string, unknown>>('settings.appearance', {});
  const theme = String(appearance.theme ?? 'dark');
  const colorScheme = String(appearance.colorScheme ?? 'amber');
  return (
    <div className="np-grid np-grid-2">
      <Card title="Theme" subtitle="Smoked beeswax dark or sunlit honeycomb light, tuned for AA contrast." icon={<Palette size={18} />}>
        <Field label="Color mode">
          <Segmented
            ariaLabel="Color mode"
            options={THEME_OPTIONS}
            value={theme as 'dark' | 'light' | 'system'}
            onChange={(value) => setPath('settings.appearance.theme', value)}
          />
        </Field>
        <div className="np-field-block">
          <p className="np-kicker">Accent</p>
          <div className="np-accent-grid" role="group" aria-label="Accent color">
            {ACCENTS.map((accent) => (
              <button
                key={accent.id}
                type="button"
                className={`np-accent-swatch${colorScheme === accent.id ? ' is-active' : ''}`}
                aria-pressed={colorScheme === accent.id}
                onClick={() => setPath('settings.appearance.colorScheme', accent.id)}
              >
                <span className="np-accent-dot" style={{ background: accent.color }} aria-hidden="true" />
                <span>{accent.label}</span>
                {colorScheme === accent.id ? <Check size={14} aria-hidden="true" /> : null}
              </button>
            ))}
          </div>
        </div>
        <div className="np-toggle-stack">
          <Toggle
            label="Reduce motion"
            description="Disable transitions and pulsing indicators (also honours OS preference)"
            checked={Boolean(appearance.reducedMotion)}
            onChange={(checked) => setPath('settings.appearance.reducedMotion', checked)}
          />
          <Toggle
            label="Always on top"
            description="Keep the main window above the game window"
            checked={Boolean(appearance.alwaysOnTop)}
            onChange={(checked) => setPath('settings.appearance.alwaysOnTop', checked)}
          />
        </div>
        <Slider
          label="Window background opacity"
          value={Number(appearance.backgroundOpacity ?? 0.96)}
          min={0.7}
          max={1}
          step={0.01}
          formatValue={(value) => formatPercent(value * 100)}
          onChange={(value) => setPath('settings.appearance.backgroundOpacity', value)}
        />
      </Card>
      <Card title="Preview" subtitle="Tokens adapt immediately without restarting." icon={<Sun size={18} />}>
        <div className="np-theme-preview">
          <div className="np-theme-preview-head">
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
              <strong>NectarPilot</strong>
              <p className="np-hint">Theme preview · {theme} · accent {colorScheme}</p>
            </div>
          </div>
          <div className="np-inline-actions">
            <Badge tone="ok" icon={<ShieldCheck size={13} />}>
              Dry-Run
            </Badge>
            <Badge tone="danger">Kill switch F8</Badge>
          </div>
          <p className="np-preview-text">
            Raw honey accents on warm beeswax surfaces keep controls legible without competing with the game window.
          </p>
          <div className="np-inline-actions">
            <button type="button" className="np-btn np-btn-primary">
              Primary action
            </button>
            <button type="button" className="np-btn">
              Secondary
            </button>
            <span className="np-preview-link">Text link</span>
          </div>
          <div className="np-preview-progress">
            <span style={{ width: '68%' }} />
          </div>
          <p className="np-hint">
            System font stack: Segoe UI Variable Text, Segoe UI, Inter, sans-serif; Cascadia Mono for logs and code.
            Icons bundled locally via lucide-react with zero external CDN requests.
          </p>
        </div>
      </Card>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Game
// ---------------------------------------------------------------------------

function GamePanel() {
  const { setPath } = useIpc();
  const game = usePathValue<Record<string, unknown>>('settings.game', {});
  const join = usePathValue<Record<string, unknown>>('settings.game.join', {});
  const [showLink, setShowLink] = useState(false);
  return (
    <div className="np-grid np-grid-2">
      <Card title="Movement" subtitle="How the gatherer moves and snaps between targets." icon={<Gamepad2 size={18} />}>
        <Slider
          label="Move speed"
          value={Number(game.moveSpeed ?? 28)}
          min={10}
          max={60}
          step={1}
          onChange={(value) => setPath('settings.game.moveSpeed', value)}
        />
        <Field label="Movement profile">
          <Select
            aria-label="Movement profile"
            value={String(game.movementProfile ?? 'balanced')}
            onChange={(value) => setPath('settings.game.movementProfile', value)}
            options={MOVEMENT_PROFILES}
          />
        </Field>
        <Toggle
          label="Snap to grid"
          description="Quantise movement targets to a stud grid for repeatable routes"
          checked={Boolean(game.snapToGrid)}
          onChange={(checked) => setPath('settings.game.snapToGrid', checked)}
        />
      </Card>
      <Card title="Routing" subtitle="Field choice and re-entry behaviour." icon={<Network size={18} />}>
        <Field label="Field routing mode">
          <Select
            aria-label="Game field routing mode"
            value={String(game.routingMode ?? 'nearest')}
            onChange={(value) => setPath('settings.game.routingMode', value)}
            options={ROUTING_MODES}
          />
        </Field>
        <div className="np-note-row">
          <span className="np-status-text is-honey">Dry-run default</span>
          <span className="np-hint">
            Dry-run and kill-switch settings live in <strong>Macro</strong>; routing honours them automatically.
          </span>
        </div>
      </Card>
      <Card
        title="Join"
        subtitle="Private server links are secrets and are redacted from exports and diagnostics."
        icon={<KeyRound size={18} />}
        className="np-span-full"
      >
        <div className="np-form-grid np-form-grid-2">
          <Field label="Private server link (secret)">
            <div className="np-inline-input">
              <TextInput
                type={showLink ? 'text' : 'password'}
                value={String(join.privateServerLink ?? '')}
                onChange={(event) => setPath('settings.game.join.privateServerLink', event.target.value)}
                placeholder="Paste private server link (stored locally)"
                aria-label="Private server link"
                autoComplete="off"
                spellCheck={false}
              />
              <button
                type="button"
                className="np-icon-btn"
                aria-label={showLink ? 'Hide private server link' : 'Show private server link'}
                onClick={() => setShowLink((value) => !value)}
              >
                {showLink ? <EyeOff size={16} aria-hidden="true" /> : <Eye size={16} aria-hidden="true" />}
              </button>
            </div>
          </Field>
          <Field label="Hive claim method">
            <Select
              aria-label="Hive claim method"
              value={String(join.hiveClaimMethod ?? 'detect')}
              onChange={(value) => setPath('settings.game.join.hiveClaimMethod', value)}
              options={HIVE_CLAIM_METHODS}
            />
          </Field>
          <Slider
            label="Preferred hive slot"
            value={Number(join.preferredHiveSlot ?? 1)}
            min={1}
            max={6}
            step={1}
            onChange={(value) => setPath('settings.game.join.preferredHiveSlot', value)}
          />
          <Slider
            label="Reconnect after"
            value={Number(join.reconnectAfterHours ?? 0)}
            min={0}
            max={12}
            step={1}
            formatValue={(value) => (value === 0 ? 'Never' : `${value} h`)}
            onChange={(value) => setPath('settings.game.join.reconnectAfterHours', value)}
          />
          <Field label="Place id override (0 = default)">
            <NumberInput
              ariaLabel="Place id override"
              value={Number(join.placeId ?? 0)}
              min={0}
              max={9999999999}
              step={1}
              onChange={(value) => setPath('settings.game.join.placeId', value)}
            />
          </Field>
          <div className="np-toggle-stack">
            <Toggle
              label="Fallback to public server"
              description="Join a public server when the private link fails"
              checked={join.fallbackToPublicServer !== false}
              onChange={(checked) => setPath('settings.game.join.fallbackToPublicServer', checked)}
            />
          </div>
        </div>
        <p className="np-hint">
          <Lock size={12} aria-hidden="true" /> Private server links are scrubbed by <code>redactSecrets</code> before
          any preset export or diagnostic bundle leaves the app.
        </p>
      </Card>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Networking
// ---------------------------------------------------------------------------

function NetworkingPanel() {
  const { rpc, setPath } = useIpc();
  const { push } = useToast();
  const net = usePathValue<Record<string, unknown>>('settings.networking', {});
  const remoteRequests = usePathValue<RemoteRequest[]>('state.remoteRequests', []);
  const remoteSession = usePathValue<RemoteSession>('state.remote_session', {});
  const audit = usePathValue<RemoteAuditEntry[]>('state.remoteAudit', []);
  const [lanOpen, setLanOpen] = useState(false);
  const [remoteOpen, setRemoteOpen] = useState(false);

  const relayMode = String(net.relayMode ?? 'local');
  const allowLan = Boolean(net.allowLan);
  const remoteEnabled = Boolean(net.remoteEnabled);
  const aead = net.aead !== false;

  const call = async (namespace: string, method: string, params?: Record<string, unknown>, ok?: string) => {
    try {
      await rpc(namespace, method, params);
      if (ok) push(ok, 'success');
    } catch (error) {
      push(error instanceof Error ? error.message : 'Action failed', 'error');
    }
  };

  const enableLan = () => {
    setPath('settings.networking.allowLan', true);
    setPath('settings.networking.aead', true);
    setLanOpen(false);
    push('LAN relay enabled with mandatory ChaCha20-Poly1305 AEAD.', 'warn');
  };

  const disableLan = () => {
    setPath('settings.networking.allowLan', false);
    push('LAN relay disabled. Loopback only.', 'success');
  };

  const enableRemote = () => {
    setPath('settings.networking.remoteEnabled', true);
    setPath('settings.networking.requireSessionApproval', true);
    setRemoteOpen(false);
    push('Remote control enabled (approval required for every session).', 'warn');
  };

  const disableRemote = () => {
    setPath('settings.networking.remoteEnabled', false);
    push('Remote control disabled.', 'success');
  };

  const sortedAudit = [...(audit ?? [])].sort((a, b) => (a.ts < b.ts ? 1 : -1));
  const auditClass: Record<string, string> = {
    approved: 'is-warn',
    denied: 'is-neutral',
    ended: 'is-ok',
    blocked: 'is-danger',
    policy: 'is-blue',
  };

  return (
    <div className="np-grid np-grid-2">
      <Card
        title="Relay"
        subtitle="Local-first squad transport. Loopback by default; LAN requires explicit opt-in + AEAD."
        icon={<Network size={18} />}
        actions={
          <span className="np-status-text is-ok">
            <Lock size={13} aria-hidden="true" />
            Loopback lock
          </span>
        }
      >
        <Field label="Relay mode">
          <Segmented
            ariaLabel="Relay mode"
            options={RELAY_MODES}
            value={relayMode}
            onChange={(value) => setPath('settings.networking.relayMode', value)}
          />
        </Field>
        <div className="np-form-grid np-form-grid-2">
          <Field label="Bind address">
            <TextInput
              value={String(net.relayBind ?? '127.0.0.1')}
              readOnly
              aria-label="Relay bind address"
              inputSize="sm"
              className="np-readonly"
            />
          </Field>
          <Field label="Port">
            <NumberInput
              ariaLabel="Relay port"
              value={Number(net.relayPort ?? 39123)}
              min={1024}
              max={65535}
              step={1}
              inputSize="sm"
              onChange={(value) => setPath('settings.networking.relayPort', value)}
            />
          </Field>
        </div>
        {relayMode === 'self_hosted' ? (
          <Field label="Self-hosted relay URL" hint="HTTPS endpoint. No vendor cloud is used; you host it.">
            <TextInput
              value={String(net.selfHostedUrl ?? '')}
              onChange={(event) => setPath('settings.networking.selfHostedUrl', event.target.value)}
              placeholder="relay.example (your self-hosted HTTPS endpoint)"
              aria-label="Self-hosted relay URL"
            />
          </Field>
        ) : null}
        <div className={`np-lan-box${allowLan ? ' is-warning' : ''}`}>
          <Toggle
            label="Allow non-loopback LAN relay"
            description="Off by default. Requires authenticated AEAD encryption — plaintext LAN is never allowed."
            checked={allowLan}
            onChange={(checked) => {
              if (checked) setLanOpen(true);
              else disableLan();
            }}
          />
          <div className="np-inline-actions">
            <Toggle
              label="AEAD encryption (ChaCha20-Poly1305 + HKDF-SHA256)"
              checked={allowLan ? true : aead}
              disabled={allowLan}
              onChange={(checked) => {
                if (allowLan) return;
                setPath('settings.networking.aead', checked);
              }}
            />
            {allowLan ? <span className="np-status-text is-ok">Mandatory on LAN</span> : null}
          </div>
        </div>
        <div className="np-form-grid np-form-grid-2">
          <Field label="Join policy">
            <Select
              aria-label="Join policy"
              value={String(net.joinPolicy ?? 'approval')}
              onChange={(value) => setPath('settings.networking.joinPolicy', value)}
              options={JOIN_POLICIES}
            />
          </Field>
          <Slider
            label="Max squad members"
            value={Number(net.maxMembers ?? 8)}
            min={2}
            max={16}
            step={1}
            onChange={(value) => setPath('settings.networking.maxMembers', value)}
          />
        </div>
        <div className="np-toggle-stack">
          <Toggle
            label="mDNS discovery"
            description="Advertise `_nectarpilot._tcp` on the local network"
            checked={Boolean(net.mdns)}
            onChange={(checked) => setPath('settings.networking.mdns', checked)}
          />
          <Toggle
            label="Auto-start local relay"
            checked={Boolean(net.autoStart)}
            onChange={(checked) => setPath('settings.networking.autoStart', checked)}
          />
          <Toggle
            label="Auto-connect on launch"
            checked={Boolean(net.autoConnect)}
            onChange={(checked) => setPath('settings.networking.autoConnect', checked)}
          />
        </div>
        <div className="np-inline-actions">
          <button
            type="button"
            className="np-btn np-btn-primary"
            onClick={() => void call('Relay', 'StartLocal', undefined, 'Relay hub started on loopback.')}
          >
            Start relay
          </button>
          <button type="button" className="np-btn" onClick={() => void call('Relay', 'StopLocal', undefined, 'Relay hub stopped.')}>
            Stop relay
          </button>
        </div>
      </Card>

      <Card
        title="Remote control"
        subtitle="Off by default. Approval-gated, scoped, audited; protected paths are never remotely writable."
        icon={<ShieldAlert size={18} />}
        actions={
          <span className={`np-status-text ${remoteEnabled ? 'is-warn' : 'is-neutral'}`}>
            <span className="np-status-dot" aria-hidden="true" />
            {remoteEnabled ? 'Enabled' : 'Disabled'}
          </span>
        }
      >
        <Toggle
          label="Enable remote control"
          description="Opt-in. Every session requires explicit host approval, even when enabled."
          checked={remoteEnabled}
          onChange={(checked) => {
            if (checked) setRemoteOpen(true);
            else disableRemote();
          }}
        />
        <div className="np-toggle-stack">
          <Toggle
            label="Require session approval"
            description="Mandatory and cannot be turned off"
            checked={Boolean(net.requireSessionApproval !== false)}
            disabled
            onChange={() => push('Session approval is mandatory for remote control.', 'warn')}
          />
          <Toggle
            label="Allow local web dashboard preview"
            checked={net.allowWebUi !== false}
            onChange={(checked) => setPath('settings.networking.allowWebUi', checked)}
          />
        </div>
        <div className="np-form-grid np-form-grid-2">
          <Field label="Remote bind address">
            <TextInput value="127.0.0.1" readOnly aria-label="Remote bind address" inputSize="sm" className="np-readonly" />
          </Field>
          <Field label="Remote port">
            <NumberInput
              ariaLabel="Remote port"
              value={Number(net.remotePort ?? 39124)}
              min={1024}
              max={65535}
              step={1}
              inputSize="sm"
              onChange={(value) => setPath('settings.networking.remotePort', value)}
            />
          </Field>
        </div>
        <div className="np-protected-box">
          <p className="np-kicker">Blocked remotely (never writable)</p>
          <div className="np-protected-list">
            {['remote.*', 'safety.*', 'relay.allow_lan', 'secret fields', 'audit log'].map((item) => (
              <code key={item}>{item}</code>
            ))}
          </div>
        </div>

        {remoteSession.active ? (
          <div className="np-alert np-alert-warn" role="status">
            <ShieldAlert size={16} aria-hidden="true" />
            <div>
              <strong>{remoteSession.guest || 'Guest'}</strong> has{' '}
              <span className={remoteSession.permission === 'control' ? 'np-meta-danger' : 'np-meta-warn'}>
                {remoteSession.permission ?? 'view'}
              </span>{' '}
              access{remoteSession.since ? ` since ${formatDateTime(remoteSession.since)}` : ''}.
            </div>
            <button
              type="button"
              className="np-btn np-btn-sm np-btn-danger"
              onClick={() => void call('Relay', 'EndRemoteSession', undefined, 'Remote session ended.')}
            >
              End session
            </button>
          </div>
        ) : null}
      </Card>

      <Card
        title="Remote session queue"
        subtitle="Approval-gated requests. View grants read-only status; control allows scoped actions only."
        icon={<KeyRound size={18} />}
        className="np-span-full"
        actions={<span className="np-meta-text">{remoteRequests.length} pending</span>}
      >
        {!remoteEnabled ? (
          <p className="np-hint np-note-row">
            <Lock size={12} aria-hidden="true" /> Remote control is disabled. Enable it above to approve pending
            requests.
          </p>
        ) : null}
        {remoteRequests.length === 0 ? (
          <p className="np-hint">No pending remote requests.</p>
        ) : (
          <div className="np-remote-queue">
            {remoteRequests.map((request) => (
              <div key={request.id} className="np-remote-request">
                <div className="np-remote-request-info">
                  <strong>{request.guest}</strong>
                  <span className={`np-status-text ${request.scope === 'control' ? 'is-danger' : 'is-blue'}`}>{request.scope}</span>
                  <span className="np-hint">
                    {request.ip} · {timeAgo(request.requestedAt)}
                  </span>
                </div>
                <div className="np-inline-actions">
                  <button
                    type="button"
                    className="np-btn np-btn-sm"
                    disabled={!remoteEnabled}
                    onClick={() => void call('Relay', 'ApproveRemote', { id: request.id, scope: 'view' }, `Approved view access for ${request.guest}.`)}
                  >
                    Approve view
                  </button>
                  <button
                    type="button"
                    className="np-btn np-btn-sm np-btn-danger"
                    disabled={!remoteEnabled}
                    onClick={() => void call('Relay', 'ApproveRemote', { id: request.id, scope: 'control' }, `Approved control access for ${request.guest}.`)}
                  >
                    Approve control
                  </button>
                  <button
                    type="button"
                    className="np-btn np-btn-sm np-btn-ghost"
                    onClick={() => void call('Relay', 'DenyRemote', { id: request.id }, `Denied remote request from ${request.guest}.`)}
                  >
                    Deny
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}

        <div className="np-audit-list">
          <p className="np-kicker">Remote audit log (append-only, local)</p>
          {sortedAudit.length === 0 ? (
            <p className="np-hint">No remote audit events recorded.</p>
          ) : (
            <ul className="np-audit-items">
              {sortedAudit.slice(0, 12).map((entry) => (
                <li key={entry.id} className="np-audit-item">
                  <span className="np-audit-time">{formatDateTime(entry.ts)}</span>
                  <span className={`np-status-text ${auditClass[entry.action] ?? 'is-neutral'}`}>{entry.action}</span>
                  <span className="np-audit-detail">{entry.detail}</span>
                  <span className="np-audit-actor">{entry.actor}</span>
                </li>
              ))}
            </ul>
          )}
        </div>
      </Card>

      <Card title="Telemetry & privacy" subtitle="Everything here is opt-in and off by default." icon={<ShieldCheck size={18} />}>
        <div className="np-toggle-stack">
          <Toggle
            label="Share anonymous usage data"
            description="Off by default. No account identifiers, no crash uploads."
            checked={Boolean(net.telemetryEnabled)}
            onChange={(checked) => setPath('settings.networking.telemetryEnabled', checked)}
          />
          <Toggle
            label="Upload crash reports"
            description="Off by default. Nothing leaves your machine unless enabled."
            checked={Boolean(net.crashReports)}
            onChange={(checked) => setPath('settings.networking.crashReports', checked)}
          />
        </div>
        <p className="np-hint">
          NectarPilot has no vendor cloud, no account server, and no license checks. All state is local.
        </p>
      </Card>

      <Modal
        open={lanOpen}
        title="Allow LAN relay?"
        onClose={() => setLanOpen(false)}
        icon={<AlertTriangle size={18} />}
        size="sm"
        footer={
          <>
            <button type="button" className="np-btn" onClick={() => setLanOpen(false)}>
              Keep loopback only
            </button>
            <button type="button" className="np-btn np-btn-danger" onClick={enableLan}>
              Enable LAN with AEAD
            </button>
          </>
        }
      >
        <p>
          Opening the relay beyond 127.0.0.1 exposes it to your local network. Plaintext LAN traffic is never allowed:
        </p>
        <ul className="np-bullet-list">
          <li>ChaCha20-Poly1305 AEAD framing keyed via HKDF-SHA256 from the pairing code is enforced.</li>
          <li>Random nonces and a monotonic sequence counter prevent replay.</li>
          <li>You can return to loopback-only at any time.</li>
        </ul>
      </Modal>

      <Modal
        open={remoteOpen}
        title="Enable remote control?"
        onClose={() => setRemoteOpen(false)}
        icon={<ShieldAlert size={18} />}
        size="sm"
        footer={
          <>
            <button type="button" className="np-btn" onClick={() => setRemoteOpen(false)}>
              Cancel
            </button>
            <button type="button" className="np-btn np-btn-danger" onClick={enableRemote}>
              Enable with approval required
            </button>
          </>
        }
      >
        <p>Remote control is off by default. Enabling it keeps these safeguards permanently:</p>
        <ul className="np-bullet-list">
          <li>Every remote session requires explicit host approval, with a view or control scope.</li>
          <li>Protected paths (remote.*, safety.*, relay.allow_lan) and secrets are never writable remotely.</li>
          <li>Every action is written to a local, append-only audit log.</li>
          <li>Loopback bind only (127.0.0.1) with the loopback session token.</li>
        </ul>
      </Modal>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Presets
// ---------------------------------------------------------------------------

type PresetModalState =
  | { mode: 'create' }
  | { mode: 'duplicate'; source: string }
  | { mode: 'rename'; source: string }
  | { mode: 'delete'; source: string }
  | { mode: 'import' }
  | { mode: 'export'; content: string; name: string }
  | null;

function PresetsPanel() {
  const { rpc, setPath } = useIpc();
  const { push } = useToast();
  const presets = usePathValue<Record<string, PresetEntry>>('settings.presets', {});
  const activePreset = usePathValue<string>('settings.activePreset', 'Default');
  const [modal, setModal] = useState<PresetModalState>(null);
  const [nameInput, setNameInput] = useState('');
  const [descriptionInput, setDescriptionInput] = useState('');
  const [importText, setImportText] = useState('');
  const [busy, setBusy] = useState(false);

  const presetNames = Object.keys(presets ?? {});

  const openCreate = () => {
    setNameInput('');
    setDescriptionInput('');
    setModal({ mode: 'create' });
  };
  const openDuplicate = (source: string) => {
    setNameInput(`${source} Copy`);
    setModal({ mode: 'duplicate', source });
  };
  const openRename = (source: string) => {
    setNameInput(source);
    setModal({ mode: 'rename', source });
  };
  const openImport = () => {
    setImportText('');
    setModal({ mode: 'import' });
  };

  const run = async (action: () => Promise<unknown>, success: string) => {
    if (busy) return;
    setBusy(true);
    try {
      await action();
      push(success, 'success');
      setModal(null);
    } catch (error) {
      push(error instanceof Error ? error.message : 'Preset action failed', 'error');
    } finally {
      setBusy(false);
    }
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!modal) return;
    switch (modal.mode) {
      case 'create':
        void run(
          () => rpc('Preset', 'Create', { name: nameInput.trim(), description: descriptionInput.trim() || undefined }),
          `Preset "${nameInput.trim()}" created.`,
        );
        break;
      case 'duplicate':
        void run(
          () => rpc('Preset', 'Duplicate', { source: modal.source, name: nameInput.trim() }),
          `Preset duplicated as "${nameInput.trim()}".`,
        );
        break;
      case 'rename':
        void run(
          () => rpc('Preset', 'Rename', { from: modal.source, to: nameInput.trim() }),
          `Preset renamed to "${nameInput.trim()}".`,
        );
        break;
      case 'delete':
        void run(() => rpc('Preset', 'Delete', { name: modal.source }), `Preset "${modal.source}" deleted.`);
        break;
      case 'import':
        void run(() => rpc('Preset', 'Import', { text: importText }), 'Preset imported.');
        break;
      default:
        break;
    }
  };

  return (
    <div className="np-tab-content">
      <Card
        title="Presets"
        subtitle="Configuration snapshots. Exports are always sanitized so Discord tokens, webhook URLs, private server links, and bearer tokens are redacted."
        icon={<Package size={18} />}
        actions={
          <div className="np-inline-actions">
            <button type="button" className="np-btn np-btn-primary np-btn-sm" onClick={openCreate}>
              <Plus size={14} aria-hidden="true" /> New preset
            </button>
            <button type="button" className="np-btn np-btn-sm" onClick={openImport}>
              <Upload size={14} aria-hidden="true" /> Import
            </button>
            <button
              type="button"
              className="np-btn np-btn-sm"
              onClick={() =>
                void rpc<string>('Preset', 'ExportSanitized', { name: activePreset })
                  .then((content) => {
                    setModal({ mode: 'export', content: redactText(String(content)), name: activePreset });
                  })
                  .catch((error: unknown) =>
                    push(error instanceof Error ? error.message : 'Export failed', 'error'),
                  )
              }
            >
              <Download size={14} aria-hidden="true" /> Export active
            </button>
          </div>
        }
      >
        <div className="np-preset-list">
          {presetNames.map((name) => {
            const preset = presets[name] ?? {};
            const isActive = name === activePreset;
            return (
              <div key={name} className={`np-preset-card${isActive ? ' is-active' : ''}`}>
                <div className="np-preset-main">
                  <div className="np-preset-head">
                    <strong>{preset.name ?? name}</strong>
                    {isActive ? <span className="np-status-text is-honey">Active</span> : null}
                    {preset.updatedAt ? (
                      <span className="np-hint">updated {formatDateTime(preset.updatedAt)}</span>
                    ) : null}
                  </div>
                  <p className="np-hint">{preset.description ?? 'No description.'}</p>
                </div>
                <div className="np-preset-actions">
                  {!isActive ? (
                    <button
                      type="button"
                      className="np-btn np-btn-sm"
                      onClick={() => {
                        void rpc('Preset', 'SetActive', { name })
                          .then(() => push(`Preset "${name}" activated.`, 'success'))
                          .catch((error: unknown) =>
                            push(error instanceof Error ? error.message : 'Could not activate preset', 'error'),
                          );
                      }}
                    >
                      Activate
                    </button>
                  ) : null}
                  <button type="button" className="np-btn np-btn-sm" onClick={() => openDuplicate(name)}>
                    Duplicate
                  </button>
                  <button type="button" className="np-btn np-btn-sm" onClick={() => openRename(name)}>
                    <Pencil size={13} aria-hidden="true" /> Rename
                  </button>
                  <button
                    type="button"
                    className="np-btn np-btn-sm"
                    onClick={() =>
                      void rpc<string>('Preset', 'ExportSanitized', { name })
                        .then((content) => setModal({ mode: 'export', content: redactText(String(content)), name }))
                        .catch((error: unknown) =>
                          push(error instanceof Error ? error.message : 'Export failed', 'error'),
                        )
                    }
                  >
                    <Download size={13} aria-hidden="true" /> Export
                  </button>
                  <button
                    type="button"
                    className="np-btn np-btn-sm np-btn-ghost"
                    onClick={() => setModal({ mode: 'delete', source: name })}
                    aria-label={`Delete preset ${name}`}
                  >
                    <Trash2 size={13} aria-hidden="true" />
                  </button>
                </div>
              </div>
            );
          })}
        </div>
        <div className="np-note-row">
          <span className="np-status-text is-ok">
            <ShieldCheck size={13} aria-hidden="true" />
            Sanitized import / export
          </span>
          <span className="np-hint">
            Active preset also applies live settings for gather, collect, tools, appearance, game, networking, and
            hotkeys when activated.
          </span>
          <button type="button" className="np-link-btn" onClick={() => setPath('settings.activePreset', activePreset)}>
            Sync label
          </button>
        </div>
      </Card>

      <Modal
        open={modal !== null}
        title={
          modal?.mode === 'create'
            ? 'Create preset'
            : modal?.mode === 'duplicate'
              ? `Duplicate "${modal.source}"`
              : modal?.mode === 'rename'
                ? `Rename "${modal.source}"`
                : modal?.mode === 'delete'
                  ? `Delete "${modal.source}"?`
                  : modal?.mode === 'import'
                    ? 'Import preset'
                    : modal?.mode === 'export'
                      ? `Export "${modal.name}" (sanitized)`
                      : 'Preset'
        }
        onClose={() => setModal(null)}
        size={modal?.mode === 'import' || modal?.mode === 'export' ? 'lg' : 'sm'}
        icon={<Package size={18} />}
        footer={
          modal?.mode === 'export' ? (
            <>
              <button type="button" className="np-btn" onClick={() => setModal(null)}>
                Close
              </button>
              <button
                type="button"
                className="np-btn np-btn-primary"
                onClick={() => {
                  if (modal.mode === 'export') {
                    void navigator.clipboard
                      ?.writeText(modal.content)
                      .then(() => push('Sanitized preset copied to clipboard.', 'success'))
                      .catch(() => push('Clipboard unavailable in this context.', 'warn'));
                  }
                }}
              >
                <Copy size={14} aria-hidden="true" /> Copy sanitized preset
              </button>
            </>
          ) : modal?.mode === 'import' || modal?.mode === 'delete' ? (
            <>
              <button type="button" className="np-btn" onClick={() => setModal(null)}>
                Cancel
              </button>
              <button
                type="submit"
                form="np-preset-form"
                className={`np-btn ${modal.mode === 'delete' ? 'np-btn-danger' : 'np-btn-primary'}`}
                disabled={busy || (modal.mode === 'import' && !importText.trim())}
              >
                {modal.mode === 'delete' ? 'Delete preset' : 'Import preset'}
              </button>
            </>
          ) : (
            <>
              <button type="button" className="np-btn" onClick={() => setModal(null)}>
                Cancel
              </button>
              <button type="submit" form="np-preset-form" className="np-btn np-btn-primary" disabled={busy || !nameInput.trim()}>
                Save
              </button>
            </>
          )
        }
      >
        {modal?.mode === 'export' ? (
          <>
            <p className="np-hint">
              Secrets are replaced with <code>[REDACTED]</code> before export. Review before sharing.
            </p>
            <pre className="np-code-block" data-testid="preset-export-preview">
              {modal.content}
            </pre>
          </>
        ) : modal?.mode === 'import' ? (
          <form id="np-preset-form" onSubmit={submit}>
            <Field label="Preset JSON" hint="Paste a sanitized NectarPilot preset export. Invalid JSON is rejected.">
              <textarea
                className="np-textarea"
                rows={10}
                value={importText}
                onChange={(event) => setImportText(event.target.value)}
                placeholder={'{\n  "schema": "nectarpilot.preset.v1",\n  "name": "My Preset",\n  "config": {}\n}'}
                aria-label="Preset JSON"
              />
            </Field>
          </form>
        ) : modal?.mode === 'delete' ? (
          <p>
            Delete preset <strong>{modal.source}</strong>? This cannot be undone. The active preset cannot be deleted.
          </p>
        ) : (
          <form id="np-preset-form" onSubmit={submit}>
            <Field label={modal?.mode === 'rename' ? 'New name' : 'Preset name'}>
              <TextInput
                value={nameInput}
                onChange={(event) => setNameInput(event.target.value)}
                aria-label={modal?.mode === 'rename' ? 'New name' : 'Preset name'}
                autoFocus
                placeholder="e.g. Night Blue"
              />
            </Field>
            {modal?.mode === 'create' ? (
              <Field label="Description (optional)">
                <TextInput
                  value={descriptionInput}
                  onChange={(event) => setDescriptionInput(event.target.value)}
                  aria-label="Preset description"
                  placeholder="What is this preset for?"
                />
              </Field>
            ) : null}
          </form>
        )}
      </Modal>
    </div>
  );
}

// ---------------------------------------------------------------------------
// About
// ---------------------------------------------------------------------------

function AboutPanel() {
  const { status } = useIpc();
  const safetyPoints = [
    ['Dry-run by default', 'Capture and planning work without sending OS input until you explicitly unlock live mode.'],
    ['F8 kill switch', 'Always-available global hotkey halts all input and latches until reset.'],
    ['Loopback-first networking', 'IPC and relay bind 127.0.0.1 by default; LAN relay requires opt-in plus AEAD encryption.'],
    ['Approval-gated remote control', 'Off by default. Every session approved, scoped, protected paths blocked, locally audited.'],
    ['No telemetry by default', 'No vendor cloud, no account server, no license checks, no DRM.'],
    ['Redaction everywhere', 'Tokens, webhooks, private server links, and bearer tokens are scrubbed from exports.'],
  ];
  return (
    <div className="np-grid np-grid-2">
      <Card title="NectarPilot" subtitle="Clean-room open-source Bee Swarm Simulator macro." icon={<Info size={18} />}>
        <div className="np-about-hero">
          <span className="np-brand-mark np-brand-mark-lg" aria-hidden="true">
            <svg viewBox="0 0 32 32" width="46" height="46" fill="none">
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
            <h3 className="np-about-title">NectarPilot</h3>
            <p className="np-hint">Version 0.3.0 · Clean-room MIT</p>
            <p className="np-meta-text" style={{ marginTop: 4 }}>
              <span className={`np-status-text ${status.offline ? 'is-honey' : 'is-ok'}`}>
                <span className="np-status-dot" aria-hidden="true" />
                {status.offline ? 'Offline Preview' : 'Loopback IPC'}
              </span>
            </p>
          </div>
        </div>
        <p className="np-preview-text">
          NectarPilot is an independent, clean-room open-source project. It is not affiliated with, endorsed by, or
          associated with Roblox Corporation or Bee Swarm Simulator. It exists to make automation transparent,
          auditable, and community-owned.
        </p>
        <div className="np-about-meta">
          <div>
            <span className="np-kicker">UI stack</span>
            <span>React 19, TypeScript, Vite, lucide-react (bundled locally), zero external CDN URLs.</span>
          </div>
          <div>
            <span className="np-kicker">Security</span>
            <span>
              Strict CSP (<code>default-src &apos;self&apos;</code>), no eval, no inline scripts, no remote fonts or
              images.
            </span>
          </div>
          <div>
            <span className="np-kicker">Fonts</span>
            <span>Segoe UI Variable Text, Segoe UI, Inter, sans-serif; Cascadia Mono for logs and code.</span>
          </div>
        </div>
        <div className="np-about-links">
          <a className="np-btn np-btn-sm" href="?window=dashboard" target="_blank" rel="noopener noreferrer">
            Open Compact Dashboard
          </a>
          <a className="np-btn np-btn-sm" href="?window=relay" target="_blank" rel="noopener noreferrer">
            Open Squads &amp; Relay
          </a>
          <a className="np-btn np-btn-sm" href="?window=studio" target="_blank" rel="noopener noreferrer">
            Open Profile Studio
          </a>
        </div>
      </Card>
      <Card title="Safety & license" subtitle="Non-negotiable defaults baked into every window." icon={<ShieldCheck size={18} />}>
        <ul className="np-safety-points">
          {safetyPoints.map(([title, detail]) => (
            <li key={title}>
              <ShieldCheck size={15} aria-hidden="true" />
              <div>
                <strong>{title}</strong>
                <p className="np-hint">{detail}</p>
              </div>
            </li>
          ))}
        </ul>
        <div className="np-license-box">
          <p className="np-kicker">MIT License</p>
          <p className="np-hint">
            Copyright © NectarPilot contributors. Permission is hereby granted, free of charge, to any person obtaining
            a copy of this software and associated documentation files, to deal in the Software without restriction,
            including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or
            sell copies, subject to the conditions of the MIT License. THE SOFTWARE IS PROVIDED &quot;AS IS&quot;,
            WITHOUT WARRANTY OF ANY KIND.
          </p>
        </div>
        <p className="np-hint">
          <FileJson size={12} aria-hidden="true" /> Local architecture: this React 19, TypeScript, and Vite interface
          is served from the loopback IPC handler inside the Tauri v2 desktop shell with a strict CSP header.
        </p>
      </Card>
    </div>
  );
}
