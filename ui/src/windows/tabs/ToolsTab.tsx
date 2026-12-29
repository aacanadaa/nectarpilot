import { useState, type ReactNode } from 'react';
import {
  ArrowDown,
  ArrowUp,
  Crown,
  Droplets,
  FlaskConical,
  Keyboard,
  RefreshCcw,
  Route,
  Server,
  ShieldCheck,
  Syringe,
  Zap,
} from 'lucide-react';
import { Card } from '../../components/Card';
import { Toggle } from '../../components/Toggle';
import { Slider } from '../../components/Slider';
import { Tabs } from '../../components/Tabs';
import { Chip, Field, ProgressBar, Select } from '../../components/controls';
import { usePathValue } from '../../lib/store';
import { useIpc } from '../../lib/ipcContext';
import { useToast } from '../../components/Toast';
import { FIELDS, fieldName } from '../../lib/planters';
import { BOOST_ITEMS, HOTBAR_ITEMS, PATTERNS } from '../../lib/mockState';
import { formatCompact } from '../../lib/format';

type ToolTabId =
  | 'auto_jelly'
  | 'field_boost'
  | 'rbc'
  | 'tad_sync'
  | 'vic_hop'
  | 'mondo_hop'
  | 'server_hop'
  | 'hotbar';

interface AltBase {
  id: string;
  name: string;
  enabled?: boolean;
  field?: string;
}

interface AutoJellyConfig {
  enabled?: boolean;
  royalJelly?: boolean;
  starJelly?: boolean;
  maxBeeLevel?: number;
  keepGifted?: boolean;
  keepEvent?: boolean;
  onlyNonGifted?: boolean;
  maxPerRun?: number;
  reserveRoyalJelly?: number;
}

interface FieldBoostConfig {
  enabled?: boolean;
  item?: string;
  maxPerHour?: number;
  minHoneyReserve?: number;
  maxPerSession?: number;
  cadenceSec?: number;
  fields?: string[];
}

interface RbcConfig {
  enabled?: boolean;
  pattern?: string;
  intervalSec?: number;
  targetField?: string;
  alts?: AltBase[];
  fields?: string[];
}

interface TadSyncConfig {
  enabled?: boolean;
  targetField?: string;
  intervalSec?: number;
  thresholdSec?: number;
  alts?: AltBase[];
  glitterExtend?: { enabled?: boolean; minGlitter?: number; extendSec?: number };
}

interface VicHopConfig {
  enabled?: boolean;
  intervalSec?: number;
  preferFields?: string[];
  autoServerHop?: boolean;
  maxRetries?: number;
  searchFields?: string[];
  searchPlayers?: number;
}

interface MondoHopConfig {
  enabled?: boolean;
  intervalSec?: number;
  minPlayers?: number;
  lootPriority?: string[];
}

interface ServerHopConfig {
  enabled?: boolean;
  triggerEmpty?: boolean;
  triggerLowPlayers?: boolean;
  triggerAfterHours?: boolean;
  afterHours?: number;
  minPlayers?: number;
  maxAttempts?: number;
  region?: string;
  cooldownSec?: number;
}

interface HotbarSlot {
  slot?: number;
  item?: string;
  trigger?: string;
  intervalSec?: number;
  enabled?: boolean;
}

interface ToolsState {
  autoJelly?: AutoJellyConfig;
  fieldBoost?: FieldBoostConfig;
  rbc?: RbcConfig;
  tadSync?: TadSyncConfig;
  vicHop?: VicHopConfig;
  mondoHop?: MondoHopConfig;
  serverHop?: ServerHopConfig;
  hotbar?: { enabled?: boolean; slots?: HotbarSlot[] };
}

const FIELD_OPTIONS = FIELDS.map((field) => ({ value: field.id, label: field.name }));
const PATTERN_OPTIONS = PATTERNS.map((pattern) => ({
  value: pattern.id,
  label: `${pattern.label} · ${pattern.kind.toUpperCase()}`,
}));
const BOOST_OPTIONS = BOOST_ITEMS.map((item) => ({ value: item.id, label: item.label }));
const HOTBAR_ITEM_OPTIONS = HOTBAR_ITEMS.map((item) => ({ value: item.id, label: item.label }));
const HOTBAR_TRIGGERS = [
  { value: 'on_cooldown', label: 'On cooldown' },
  { value: 'interval', label: 'Every N seconds' },
  { value: 'low_buff', label: 'Low buff' },
  { value: 'manual', label: 'Manual only' },
];
const REGION_OPTIONS = [
  { value: 'auto', label: 'Auto (fastest)' },
  { value: 'us-east', label: 'US East' },
  { value: 'us-west', label: 'US West' },
  { value: 'eu', label: 'Europe' },
  { value: 'asia', label: 'Asia' },
];

const TOOL_TABS: { id: ToolTabId; label: string; icon: ReactNode }[] = [
  { id: 'auto_jelly', label: 'Auto-Jelly', icon: <Syringe size={14} /> },
  { id: 'field_boost', label: 'Auto Field Boost', icon: <Zap size={14} /> },
  { id: 'rbc', label: 'RBC Gather', icon: <Route size={14} /> },
  { id: 'tad_sync', label: 'Tad Sync', icon: <RefreshCcw size={14} /> },
  { id: 'vic_hop', label: 'Vic Hop', icon: <FlaskConical size={14} /> },
  { id: 'mondo_hop', label: 'Mondo Hop', icon: <Crown size={14} /> },
  { id: 'server_hop', label: 'Server Hop', icon: <Server size={14} /> },
  { id: 'hotbar', label: 'Hotbar', icon: <Keyboard size={14} /> },
];

export function ToolsTab() {
  const [tool, setTool] = useState<ToolTabId>('auto_jelly');
  return (
    <div className="np-tab-content">
      <Tabs
        ariaLabel="Automation tools"
        variant="pill"
        tabs={TOOL_TABS}
        active={tool}
        onChange={setTool}
        className="np-tool-tabs"
      />
      <div role="tabpanel" aria-label={TOOL_TABS.find((entry) => entry.id === tool)?.label}>
        {tool === 'auto_jelly' ? <AutoJellyPanel /> : null}
        {tool === 'field_boost' ? <FieldBoostPanel /> : null}
        {tool === 'rbc' ? <RbcPanel /> : null}
        {tool === 'tad_sync' ? <TadSyncPanel /> : null}
        {tool === 'vic_hop' ? <VicHopPanel /> : null}
        {tool === 'mondo_hop' ? <MondoHopPanel /> : null}
        {tool === 'server_hop' ? <ServerHopPanel /> : null}
        {tool === 'hotbar' ? <HotbarPanel /> : null}
      </div>
    </div>
  );
}

function SetupNotice() {
  return (
    <p className="np-tool-notice">
      <ShieldCheck size={15} aria-hidden="true" />
      <span>
        <strong>Dry-run safe:</strong> Every tool respects the global kill switch, dry-run lock, and action rate
        budget (600 actions/min). Live input requires an explicit unlock in Settings → Macro.
      </span>
    </p>
  );
}

function AutoJellyPanel() {
  const { setPath } = useIpc();
  const { push } = useToast();
  const tools = usePathValue<ToolsState>('settings.tools', {});
  const jelly = tools.autoJelly ?? {};
  const maxPerRun = jelly.maxPerRun ?? 50;
  const reserve = jelly.reserveRoyalJelly ?? 25;
  return (
    <div className="np-grid np-grid-2">
      <Card
        title="Auto-Jelly"
        subtitle="Use jelly on eligible bees based on transparent criteria and a hard safety cap."
        icon={<Syringe size={18} />}
        actions={<span className={`np-status-text ${jelly.enabled ? 'is-honey' : 'is-neutral'}`}>{jelly.enabled ? 'Enabled' : 'Disabled'}</span>}
      >
        <Toggle
          label="Enable Auto-Jelly"
          description="Applies only to bees that fail the criteria below"
          checked={Boolean(jelly.enabled)}
          onChange={(checked) => setPath('settings.tools.autoJelly.enabled', checked)}
        />
        <div className="np-toggle-stack">
          <Toggle
            label="Use Royal Jelly"
            description="Standard royal jelly mutations"
            checked={jelly.royalJelly !== false}
            onChange={(checked) => setPath('settings.tools.autoJelly.royalJelly', checked)}
          />
          <Toggle
            label="Use Star Jelly"
            description="Star jelly (gifted chance) when available"
            checked={Boolean(jelly.starJelly)}
            onChange={(checked) => setPath('settings.tools.autoJelly.starJelly', checked)}
          />
          <Toggle
            label="Keep gifted bees"
            description="Never jelly a gifted bee"
            checked={jelly.keepGifted !== false}
            onChange={(checked) => setPath('settings.tools.autoJelly.keepGifted', checked)}
          />
          <Toggle
            label="Keep event bees"
            description="Never jelly event or limited bees"
            checked={jelly.keepEvent !== false}
            onChange={(checked) => setPath('settings.tools.autoJelly.keepEvent', checked)}
          />
          <Toggle
            label="Only non-gifted bees below level"
            description="Skip bees that already meet the level target"
            checked={jelly.onlyNonGifted !== false}
            onChange={(checked) => setPath('settings.tools.autoJelly.onlyNonGifted', checked)}
          />
        </div>
      </Card>

      <Card title="Criteria & safety cap" subtitle="Limits checked before every single jelly use." icon={<Droplets size={18} />}>
        <Slider
          label="Target bee level"
          value={jelly.maxBeeLevel ?? 4}
          min={1}
          max={25}
          step={1}
          onChange={(value) => setPath('settings.tools.autoJelly.maxBeeLevel', value)}
        />
        <Slider
          label="Max jellies per run"
          value={maxPerRun}
          min={5}
          max={200}
          step={5}
          onChange={(value) => setPath('settings.tools.autoJelly.maxPerRun', value)}
        />
        <Slider
          label="Reserve royal jelly"
          value={reserve}
          min={0}
          max={100}
          step={5}
          onChange={(value) => setPath('settings.tools.autoJelly.reserveRoyalJelly', value)}
        />
        <div className="np-gauge-block">
          <div className="np-gauge-head">
            <span className="np-kicker">Run budget</span>
            <span className="np-hint">
              {Math.min(12, maxPerRun)} eligible / cap {maxPerRun}
            </span>
          </div>
          <ProgressBar value={Math.min(12, maxPerRun)} max={maxPerRun} tone="honey" label="Auto-jelly run budget" />
          <p className="np-hint">
            Stops early if fewer than <strong>{reserve}</strong> royal jellies remain in the backpack.
          </p>
        </div>
        <div className="np-inline-actions">
          <button
            type="button"
            className="np-btn np-btn-primary"
            onClick={() => push('Auto-Jelly dry-run queued: 12 eligible bees, 0 items consumed.', 'success')}
          >
            Run once (dry-run)
          </button>
          <button type="button" className="np-btn np-btn-ghost" onClick={() => push('Eligibility preview refreshed.', 'info')}>
            Refresh preview
          </button>
        </div>
        <SetupNotice />
      </Card>
    </div>
  );
}

function FieldBoostPanel() {
  const { setPath } = useIpc();
  const { push } = useToast();
  const tools = usePathValue<ToolsState>('settings.tools', {});
  const boost = tools.fieldBoost ?? {};
  const maxPerHour = boost.maxPerHour ?? 6;
  const selectedFields = boost.fields ?? [];
  const toggleField = (fieldId: string) => {
    const next = selectedFields.includes(fieldId)
      ? selectedFields.filter((entry) => entry !== fieldId)
      : [...selectedFields, fieldId];
    setPath('settings.tools.fieldBoost.fields', next);
  };
  return (
    <div className="np-grid np-grid-2">
      <Card
        title="Auto Field Boost"
        subtitle="Use field boost items on cadence while respecting honey reserve and hourly limits."
        icon={<Zap size={18} />}
        actions={<span className={`np-status-text ${boost.enabled ? 'is-honey' : 'is-neutral'}`}>{boost.enabled ? 'Enabled' : 'Disabled'}</span>}
      >
        <Toggle
          label="Enable Auto Field Boost"
          checked={Boolean(boost.enabled)}
          onChange={(checked) => setPath('settings.tools.fieldBoost.enabled', checked)}
        />
        <Field label="Boost item">
          <Select
            aria-label="Boost item"
            value={boost.item ?? 'red_extract'}
            onChange={(value) => setPath('settings.tools.fieldBoost.item', value)}
            options={BOOST_OPTIONS}
          />
        </Field>
        <Slider
          label="Cadence"
          value={boost.cadenceSec ?? 20}
          min={5}
          max={120}
          step={5}
          unit="s"
          onChange={(value) => setPath('settings.tools.fieldBoost.cadenceSec', value)}
        />
        <div className="np-gauge-block">
          <div className="np-gauge-head">
            <span className="np-kicker">Hourly usage</span>
            <span className="np-hint">2 of {maxPerHour} boosts used</span>
          </div>
          <ProgressBar value={2} max={maxPerHour} tone="honey" label="Hourly field boost usage" />
        </div>
      </Card>
      <Card title="Limits & fields" subtitle="Hard caps that stop boosting even when a boost is available." icon={<Droplets size={18} />}>
        <Slider
          label="Max boosts per hour"
          value={maxPerHour}
          min={1}
          max={24}
          step={1}
          onChange={(value) => setPath('settings.tools.fieldBoost.maxPerHour', value)}
        />
        <Slider
          label="Max boosts per session"
          value={boost.maxPerSession ?? 12}
          min={1}
          max={50}
          step={1}
          onChange={(value) => setPath('settings.tools.fieldBoost.maxPerSession', value)}
        />
        <Slider
          label="Minimum honey reserve"
          value={boost.minHoneyReserve ?? 5_000_000}
          min={0}
          max={50_000_000}
          step={500_000}
          formatValue={(value) => formatCompact(value)}
          onChange={(value) => setPath('settings.tools.fieldBoost.minHoneyReserve', value)}
        />
        <div className="np-field-block">
          <p className="np-kicker">Allowed fields</p>
          <div className="np-chip-row">
            {FIELDS.map((field) => (
              <Chip
                key={field.id}
                label={field.name}
                color={field.color}
                active={selectedFields.includes(field.id)}
                onClick={() => toggleField(field.id)}
              />
            ))}
          </div>
        </div>
        <div className="np-inline-actions">
          <button
            type="button"
            className="np-btn np-btn-primary"
            onClick={() => push('Field boost dry-run queued for the next allowed field.', 'success')}
          >
            Boost now (dry-run)
          </button>
        </div>
        <SetupNotice />
      </Card>
    </div>
  );
}

function altTogglePath(prefix: 'rbc' | 'tadSync', index: number, key: 'enabled' | 'field'): string {
  return `settings.tools.${prefix}.alts.${index}.${key}`;
}

function RbcPanel() {
  const { rpc, setPath } = useIpc();
  const { push } = useToast();
  const tools = usePathValue<ToolsState>('settings.tools', {});
  const rbc = tools.rbc ?? {};
  const selectedFields = rbc.fields ?? [];
  const alts = rbc.alts ?? [];
  const toggleListField = (fieldId: string) => {
    const next = selectedFields.includes(fieldId)
      ? selectedFields.filter((entry) => entry !== fieldId)
      : [...selectedFields, fieldId];
    setPath('settings.tools.rbc.fields', next);
  };
  const call = async (method: string, params?: Record<string, unknown>, ok?: string) => {
    try {
      await rpc('Field', method, params);
      if (ok) push(ok, 'success');
    } catch (error) {
      push(error instanceof Error ? error.message : 'RBC action failed', 'error');
    }
  };
  return (
    <div className="np-grid np-grid-2">
      <Card
        title="RBC Gather"
        subtitle="Coordinated red-boost cluster gathering with alt rotation and a field picker."
        icon={<Route size={18} />}
        actions={<span className={`np-status-text ${rbc.enabled ? 'is-honey' : 'is-neutral'}`}>{rbc.enabled ? 'Enabled' : 'Disabled'}</span>}
      >
        <Toggle
          label="Enable RBC Gather"
          checked={Boolean(rbc.enabled)}
          onChange={(checked) => setPath('settings.tools.rbc.enabled', checked)}
        />
        <Field label="Gather pattern">
          <Select
            aria-label="RBC pattern"
            value={rbc.pattern ?? 'field_sweep'}
            onChange={(value) => setPath('settings.tools.rbc.pattern', value)}
            options={PATTERN_OPTIONS}
          />
        </Field>
        <div className="np-form-grid np-form-grid-2">
          <Field label="Target field">
            <Select
              aria-label="RBC target field"
              value={rbc.targetField ?? 'blue_flower'}
              onChange={(value) => setPath('settings.tools.rbc.targetField', value)}
              options={FIELD_OPTIONS}
            />
          </Field>
          <Slider
            label="Rotation interval"
            value={rbc.intervalSec ?? 45}
            min={10}
            max={180}
            step={5}
            unit="s"
            compact
            onChange={(value) => setPath('settings.tools.rbc.intervalSec', value)}
          />
        </div>
        <div className="np-field-block">
          <p className="np-kicker">Field picker (allowed fields)</p>
          <div className="np-chip-row">
            {FIELDS.map((field) => (
              <Chip
                key={field.id}
                label={field.name}
                color={field.color}
                active={selectedFields.includes(field.id)}
                onClick={() => toggleListField(field.id)}
              />
            ))}
          </div>
        </div>
      </Card>
      <Card
        title="Fuzzy Alts"
        subtitle="Alt accounts that follow the RBC rotation on their own field."
        icon={<RefreshCcw size={18} />}
        actions={
          <div className="np-inline-actions">
            <button type="button" className="np-btn np-btn-sm" onClick={() => void call('MoveAlt', { id: alts[0]?.id ?? 'alt-1' }, 'Alt moved in rotation.')}>
              <ArrowUp size={12} aria-hidden="true" /> Move alt
            </button>
            <button type="button" className="np-btn np-btn-sm np-btn-ghost" onClick={() => void call('ResetAlt', undefined, 'Alt rotation reset.')}>
              Reset alt
            </button>
          </div>
        }
      >
        <div className="np-alt-list">
          {alts.map((alt, index) => (
            <div key={alt.id} className={`np-alt-row${alt.enabled ? ' is-enabled' : ''}`}>
              <div className="np-alt-main">
                <Toggle
                  label={alt.name ?? alt.id}
                  description={`Account ${alt.id}`}
                  checked={Boolean(alt.enabled)}
                  onChange={(checked) => setPath(altTogglePath('rbc', index, 'enabled'), checked)}
                />
              </div>
              <Select
                aria-label={`Field for ${alt.name ?? alt.id}`}
                value={alt.field ?? 'blue_flower'}
                onChange={(value) => setPath(altTogglePath('rbc', index, 'field'), value)}
                options={FIELD_OPTIONS}
                className="np-select-sm"
              />
            </div>
          ))}
        </div>
        <p className="np-hint">
          Active alt field: <strong>{fieldName(rbc.targetField ?? 'blue_flower')}</strong>. Alt rotation order is synced
          through the local relay.
        </p>
        <SetupNotice />
      </Card>
    </div>
  );
}

function TadSyncPanel() {
  const { setPath } = useIpc();
  const tools = usePathValue<ToolsState>('settings.tools', {});
  const tad = tools.tadSync ?? {};
  const alts = tad.alts ?? [];
  const glitter = tad.glitterExtend ?? {};
  return (
    <div className="np-grid np-grid-2">
      <Card
        title="Tad Sync"
        subtitle="Synchronise alt accounts around tadpole events and glitter windows."
        icon={<RefreshCcw size={18} />}
        actions={<span className={`np-status-text ${tad.enabled ? 'is-honey' : 'is-neutral'}`}>{tad.enabled ? 'Enabled' : 'Disabled'}</span>}
      >
        <Toggle
          label="Enable Tad Sync"
          checked={Boolean(tad.enabled)}
          onChange={(checked) => setPath('settings.tools.tadSync.enabled', checked)}
        />
        <Field label="Target field">
          <Select
            aria-label="Tad Sync target field"
            value={tad.targetField ?? 'blue_flower'}
            onChange={(value) => setPath('settings.tools.tadSync.targetField', value)}
            options={FIELD_OPTIONS}
          />
        </Field>
        <div className="np-form-grid np-form-grid-2">
          <Slider
            label="Sync interval"
            value={tad.intervalSec ?? 30}
            min={10}
            max={120}
            step={5}
            unit="s"
            compact
            onChange={(value) => setPath('settings.tools.tadSync.intervalSec', value)}
          />
          <Slider
            label="Sync threshold"
            value={tad.thresholdSec ?? 8}
            min={2}
            max={30}
            step={1}
            unit="s"
            compact
            onChange={(value) => setPath('settings.tools.tadSync.thresholdSec', value)}
          />
        </div>
        <div className="np-field-block">
          <p className="np-kicker">Alts in sync group</p>
          <div className="np-alt-list">
            {alts.map((alt, index) => (
              <div key={alt.id} className={`np-alt-row${alt.enabled ? ' is-enabled' : ''}`}>
                <Toggle
                  label={alt.name ?? alt.id}
                  description={`Account ${alt.id}`}
                  checked={Boolean(alt.enabled)}
                  onChange={(checked) => setPath(altTogglePath('tadSync', index, 'enabled'), checked)}
                />
              </div>
            ))}
          </div>
        </div>
      </Card>
      <Card
        title="Glitter Extend"
        subtitle="Extend active glitter windows on alts when enough glitter is available."
        icon={<Droplets size={18} />}
        actions={<span className={`np-status-text ${glitter.enabled ? 'is-honey' : 'is-neutral'}`}>{glitter.enabled ? 'On' : 'Off'}</span>}
      >
        <Toggle
          label="Enable Glitter Extend"
          description="Keep glitter active across the sync group"
          checked={Boolean(glitter.enabled)}
          onChange={(checked) => setPath('settings.tools.tadSync.glitterExtend.enabled', checked)}
        />
        <Slider
          label="Minimum glitter"
          value={glitter.minGlitter ?? 10}
          min={1}
          max={50}
          step={1}
          onChange={(value) => setPath('settings.tools.tadSync.glitterExtend.minGlitter', value)}
        />
        <Slider
          label="Extend duration"
          value={glitter.extendSec ?? 20}
          min={5}
          max={60}
          step={5}
          unit="s"
          onChange={(value) => setPath('settings.tools.tadSync.glitterExtend.extendSec', value)}
        />
        <p className="np-hint">
          Extends only while the main account's buff timer is under {tad.thresholdSec ?? 8}s and glitter remains above{' '}
          {glitter.minGlitter ?? 10}.
        </p>
        <SetupNotice />
      </Card>
    </div>
  );
}

function VicHopPanel() {
  const { setPath } = useIpc();
  const tools = usePathValue<ToolsState>('settings.tools', {});
  const vic = tools.vicHop ?? {};
  const prefer = vic.preferFields ?? [];
  const search = vic.searchFields ?? [];
  const toggle = (path: 'preferFields' | 'searchFields', fieldId: string) => {
    const current = path === 'preferFields' ? prefer : search;
    const next = current.includes(fieldId) ? current.filter((entry) => entry !== fieldId) : [...current, fieldId];
    setPath(`settings.tools.vicHop.${path}`, next);
  };
  return (
    <div className="np-grid np-grid-2">
      <Card
        title="Vic Hop"
        subtitle="Hop servers and fields hunting for Vic events."
        icon={<FlaskConical size={18} />}
        actions={<span className={`np-status-text ${vic.enabled ? 'is-honey' : 'is-neutral'}`}>{vic.enabled ? 'Enabled' : 'Disabled'}</span>}
      >
        <Toggle
          label="Enable Vic Hop"
          checked={Boolean(vic.enabled)}
          onChange={(checked) => setPath('settings.tools.vicHop.enabled', checked)}
        />
        <Slider
          label="Hop interval"
          value={vic.intervalSec ?? 120}
          min={30}
          max={300}
          step={10}
          unit="s"
          onChange={(value) => setPath('settings.tools.vicHop.intervalSec', value)}
        />
        <div className="np-field-block">
          <p className="np-kicker">Prefer fields</p>
          <div className="np-chip-row">
            {FIELDS.map((field) => (
              <Chip
                key={field.id}
                label={field.name}
                color={field.color}
                active={prefer.includes(field.id)}
                onClick={() => toggle('preferFields', field.id)}
              />
            ))}
          </div>
        </div>
        <div className="np-field-block">
          <p className="np-kicker">Search fields</p>
          <div className="np-chip-row">
            {FIELDS.map((field) => (
              <Chip
                key={field.id}
                label={field.name}
                color={field.color}
                active={search.includes(field.id)}
                onClick={() => toggle('searchFields', field.id)}
              />
            ))}
          </div>
        </div>
        <p className="np-hint">
          Searching {search.length} fields · preferring {prefer.length}. Rate-limited by the server hop cooldown.
        </p>
      </Card>
      <Card title="Main & searcher" subtitle="Retry policy when a hop lands in an empty server." icon={<Server size={18} />}>
        <Toggle
          label="Auto server hop on failure"
          description="Hop again when the Vic window is missed"
          checked={vic.autoServerHop !== false}
          onChange={(checked) => setPath('settings.tools.vicHop.autoServerHop', checked)}
        />
        <Slider
          label="Max retries"
          value={vic.maxRetries ?? 3}
          min={1}
          max={10}
          step={1}
          onChange={(value) => setPath('settings.tools.vicHop.maxRetries', value)}
        />
        <Slider
          label="Search players threshold"
          value={vic.searchPlayers ?? 2}
          min={1}
          max={8}
          step={1}
          onChange={(value) => setPath('settings.tools.vicHop.searchPlayers', value)}
        />
        <SetupNotice />
      </Card>
    </div>
  );
}

function MondoHopPanel() {
  const { setPath } = useIpc();
  const { push } = useToast();
  const tools = usePathValue<ToolsState>('settings.tools', {});
  const mondo = tools.mondoHop ?? {};
  const priority = mondo.lootPriority ?? [];
  const move = (index: number, direction: -1 | 1) => {
    const target = index + direction;
    if (target < 0 || target >= priority.length) return;
    const next = priority.slice();
    const [item] = next.splice(index, 1);
    next.splice(target, 0, item);
    setPath('settings.tools.mondoHop.lootPriority', next);
  };
  return (
    <div className="np-grid np-grid-2">
      <Card
        title="Mondo Hop"
        subtitle="Find Mondo Chick lobbies and prioritise the loot you care about."
        icon={<Crown size={18} />}
        actions={<span className={`np-status-text ${mondo.enabled ? 'is-honey' : 'is-neutral'}`}>{mondo.enabled ? 'Enabled' : 'Disabled'}</span>}
      >
        <Toggle
          label="Enable Mondo Hop"
          checked={Boolean(mondo.enabled)}
          onChange={(checked) => setPath('settings.tools.mondoHop.enabled', checked)}
        />
        <Slider
          label="Hop interval"
          value={mondo.intervalSec ?? 90}
          min={30}
          max={300}
          step={10}
          unit="s"
          onChange={(value) => setPath('settings.tools.mondoHop.intervalSec', value)}
        />
        <Slider
          label="Minimum players in server"
          value={mondo.minPlayers ?? 3}
          min={1}
          max={8}
          step={1}
          onChange={(value) => setPath('settings.tools.mondoHop.minPlayers', value)}
        />
        <div className="np-inline-actions">
          <button
            type="button"
            className="np-btn np-btn-primary"
            onClick={() => push('Mondo hop request queued (dry-run: no Roblox relaunch).', 'success')}
          >
            Hop now (dry-run)
          </button>
        </div>
        <SetupNotice />
      </Card>
      <Card title="Loot priority" subtitle="Highest priority first; used when choosing a Mondo target." icon={<ArrowUp size={18} />}>
        <ol className="np-priority-list">
          {priority.map((item, index) => (
            <li key={`${item}-${index}`} className="np-priority-item">
              <span className="np-priority-index">{index + 1}</span>
              <span className="np-priority-label">{item}</span>
              <span className="np-priority-actions">
                <button
                  type="button"
                  className="np-icon-btn np-icon-btn-sm"
                  aria-label={`Move ${item} up`}
                  disabled={index === 0}
                  onClick={() => move(index, -1)}
                >
                  <ArrowUp size={13} aria-hidden="true" />
                </button>
                <button
                  type="button"
                  className="np-icon-btn np-icon-btn-sm"
                  aria-label={`Move ${item} down`}
                  disabled={index === priority.length - 1}
                  onClick={() => move(index, 1)}
                >
                  <ArrowDown size={13} aria-hidden="true" />
                </button>
              </span>
            </li>
          ))}
        </ol>
      </Card>
    </div>
  );
}

function ServerHopPanel() {
  const { setPath } = useIpc();
  const { push } = useToast();
  const tools = usePathValue<ToolsState>('settings.tools', {});
  const hop = tools.serverHop ?? {};
  return (
    <div className="np-grid np-grid-2">
      <Card
        title="Server Hop"
        subtitle="Rejoin a fresh server when the current one is empty or below your player threshold."
        icon={<Server size={18} />}
        actions={<span className={`np-status-text ${hop.enabled ? 'is-honey' : 'is-neutral'}`}>{hop.enabled ? 'Enabled' : 'Disabled'}</span>}
      >
        <Toggle
          label="Enable Server Hop"
          checked={Boolean(hop.enabled)}
          onChange={(checked) => setPath('settings.tools.serverHop.enabled', checked)}
        />
        <div className="np-toggle-stack">
          <Toggle
            label="Trigger on empty server"
            checked={hop.triggerEmpty !== false}
            onChange={(checked) => setPath('settings.tools.serverHop.triggerEmpty', checked)}
          />
          <Toggle
            label="Trigger on low player count"
            checked={hop.triggerLowPlayers !== false}
            onChange={(checked) => setPath('settings.tools.serverHop.triggerLowPlayers', checked)}
          />
          <Toggle
            label="Trigger after hours"
            description="Rotate servers after a long session"
            checked={Boolean(hop.triggerAfterHours)}
            onChange={(checked) => setPath('settings.tools.serverHop.triggerAfterHours', checked)}
          />
        </div>
        <Slider
          label="Rotate after"
          value={hop.afterHours ?? 4}
          min={1}
          max={12}
          step={1}
          unit="h"
          onChange={(value) => setPath('settings.tools.serverHop.afterHours', value)}
        />
      </Card>
      <Card title="Limits & region" subtitle="Rate limits and retry policy for server hops." icon={<Route size={18} />}>
        <div className="np-form-grid np-form-grid-2">
          <Slider
            label="Minimum players"
            value={hop.minPlayers ?? 2}
            min={1}
            max={8}
            step={1}
            onChange={(value) => setPath('settings.tools.serverHop.minPlayers', value)}
          />
          <Slider
            label="Max attempts"
            value={hop.maxAttempts ?? 5}
            min={1}
            max={20}
            step={1}
            onChange={(value) => setPath('settings.tools.serverHop.maxAttempts', value)}
          />
          <Slider
            label="Cooldown"
            value={hop.cooldownSec ?? 60}
            min={10}
            max={300}
            step={10}
            unit="s"
            onChange={(value) => setPath('settings.tools.serverHop.cooldownSec', value)}
          />
          <Field label="Preferred region">
            <Select
              aria-label="Preferred region"
              value={hop.region ?? 'auto'}
              onChange={(value) => setPath('settings.tools.serverHop.region', value)}
              options={REGION_OPTIONS}
            />
          </Field>
        </div>
        <div className="np-inline-actions">
          <button
            type="button"
            className="np-btn np-btn-primary"
            onClick={() => push('Server hop requested (dry-run: no Roblox relaunch).', 'success')}
          >
            Hop server (dry-run)
          </button>
        </div>
        <SetupNotice />
      </Card>
    </div>
  );
}

function HotbarPanel() {
  const { setPath } = useIpc();
  const tools = usePathValue<ToolsState>('settings.tools', {});
  const hotbar = tools.hotbar ?? {};
  const slots = hotbar.slots ?? [];
  const activeCount = slots.filter((slot) => slot.enabled).length;
  return (
    <Card
      title="Hotbar Scheduler"
      subtitle="Schedule item use across the 7 hotbar slots with per-slot triggers and cadence."
      icon={<Keyboard size={18} />}
      actions={
        <div className="np-inline-actions">
          <span className="np-meta-text">{activeCount} / 7 slots active</span>
          <Toggle
            hideLabel
            ariaLabel="Enable hotbar scheduler"
            checked={hotbar.enabled !== false}
            onChange={(checked) => setPath('settings.tools.hotbar.enabled', checked)}
          />
        </div>
      }
    >
      <div className="np-hotbar-grid">
        {slots.map((slot, index) => {
          const trigger = slot.trigger ?? 'interval';
          return (
            <div key={slot.slot ?? index} className={`np-hotbar-slot${slot.enabled ? ' is-enabled' : ''}`}>
              <div className="np-hotbar-slot-head">
                <span className="np-hotbar-slot-number">Slot {slot.slot ?? index + 1}</span>
                <Toggle
                  hideLabel
                  ariaLabel={`Enable hotbar slot ${slot.slot ?? index + 1}`}
                  checked={Boolean(slot.enabled)}
                  onChange={(checked) => setPath(`settings.tools.hotbar.slots.${index}.enabled`, checked)}
                />
              </div>
              <Field label="Item">
                <Select
                  aria-label={`Hotbar slot ${slot.slot ?? index + 1} item`}
                  value={slot.item ?? 'stinger'}
                  onChange={(value) => setPath(`settings.tools.hotbar.slots.${index}.item`, value)}
                  options={HOTBAR_ITEM_OPTIONS}
                  className="np-select-sm"
                />
              </Field>
              <Field label="Trigger">
                <Select
                  aria-label={`Hotbar slot ${slot.slot ?? index + 1} trigger`}
                  value={trigger}
                  onChange={(value) => setPath(`settings.tools.hotbar.slots.${index}.trigger`, value)}
                  options={HOTBAR_TRIGGERS}
                  className="np-select-sm"
                />
              </Field>
              <Slider
                label="Interval"
                value={slot.intervalSec ?? 0}
                min={0}
                max={120}
                step={5}
                unit="s"
                compact
                disabled={trigger === 'manual' || trigger === 'on_cooldown'}
                onChange={(value) => setPath(`settings.tools.hotbar.slots.${index}.intervalSec`, value)}
              />
            </div>
          );
        })}
      </div>
      <SetupNotice />
    </Card>
  );
}
