import { useMemo, useState } from 'react';
import {
  Activity,
  Calculator,
  Flower2,
  Gauge,
  Layers,
  RefreshCw,
  Save,
  Sparkles,
  Zap,
} from 'lucide-react';
import { Card } from '../../components/Card';
import { Badge } from '../../components/Badge';
import { Toggle } from '../../components/Toggle';
import { Slider } from '../../components/Slider';
import { Tabs } from '../../components/Tabs';
import { TokenWeightEditor } from '../../components/TokenWeightEditor';
import {
  Chip,
  Field,
  Kbd,
  NumberInput,
  ProgressBar,
  Select,
} from '../../components/controls';
import { usePathValue } from '../../lib/store';
import { useIpc } from '../../lib/ipcContext';
import { useToast } from '../../components/Toast';
import { FIELDS, fieldName } from '../../lib/planters';
import { PATTERNS } from '../../lib/mockState';
import {
  PROFILE_KEYS,
  getBaselineProfile,
  profilePath,
  type AiProfile,
  type ProfileKey,
} from '../../lib/profiles';
import { TOKEN_CLASSES, getTokenClass } from '../../lib/tokens';
import { evaluateCurve, type Curve } from '../../lib/curves';
import { clamp, formatCompact, formatSigned } from '../../lib/format';

const BOOST_IDS = [
  'red_boost',
  'blue_boost',
  'white_boost',
  'focus',
  'melody',
  'haste',
  'rage',
  'bear_morph',
  'token_link',
  'inspire',
];

type GatherSettingsSection = 'general' | 'conversion' | 'field_defaults';

const ROUTING_OPTIONS = [
  { value: 'nearest', label: 'Nearest field' },
  { value: 'weighted', label: 'Weighted by score' },
  { value: 'round_robin', label: 'Round robin' },
];

const SPRINKLER_OPTIONS = [
  { value: 'supreme', label: 'Supreme sprinkler' },
  { value: 'hydro', label: 'Hydro sprinkler' },
  { value: 'paper', label: 'Paper sprinkler' },
  { value: 'petal', label: 'Petal sprinkler' },
];

const PROFILE_HIVE_TONE: Record<string, 'blue' | 'red' | 'honey' | 'neutral'> = {
  blue: 'blue',
  red: 'red',
  mixed: 'honey',
  all: 'neutral',
};

interface GatherSettings {
  movementTickMs?: number;
  maxMoveDistancePx?: number;
  stuckTimeoutSecs?: number;
  collectDistancePx?: number;
  returnToSprinkler?: boolean;
  fieldRoutingMode?: string;
  ultraMode?: boolean;
}

interface ConversionSettings {
  collectFlames?: boolean;
  convertFlames?: boolean;
  collectDupedTokens?: boolean;
  collectPreciseMarks?: boolean;
  convertPollenThreshold?: number;
  flameHeatThreshold?: number;
}

interface FieldDefaults {
  defaultPattern?: string;
  sprinklerType?: string;
  autoPlant?: boolean;
  collectGroundTokens?: boolean;
}

interface ScoreSample {
  tokenId?: string;
  ageSec?: number;
  distanceStuds?: number;
  clusterSize?: number;
  confidence?: number;
}

const TOKEN_OPTIONS = TOKEN_CLASSES.map((meta) => ({
  value: meta.id,
  label: `${meta.label}${meta.highValue ? ' ★' : ''}`,
}));

export function GatherTab() {
  const { rpc, setPath } = useIpc();
  const { push } = useToast();
  const [settingsSection, setSettingsSection] = useState<GatherSettingsSection>('general');

  const selectedField = usePathValue<string>('settings.gather.field', 'sunflower');
  const selectedPattern = usePathValue<string>('settings.gather.pattern', 'sunflower');
  const patternKind = usePathValue<string>('settings.gather.patternKind', 'lua');
  const aiEnabled = usePathValue<boolean>('settings.gather.aiEnabled', true);
  const boosts = usePathValue<Record<string, boolean>>('settings.gather.boosts', {});
  const gatherSettings = usePathValue<GatherSettings>('settings.gather.settings', {});
  const conversion = usePathValue<ConversionSettings>('settings.gather.conversion', {});
  const fieldDefaults = usePathValue<FieldDefaults>('settings.gather.fieldDefaults', {});
  const profileKey = usePathValue<string>('settings.gather.ai.profile', 'Blue');
  const sample = usePathValue<ScoreSample>('settings.gather.ai.scoreSample', {});
  const profiles = usePathValue<Record<string, AiProfile>>('settings.profiles', {});

  const activeProfile: AiProfile =
    profiles?.[profileKey] ??
    getBaselineProfile(
      (PROFILE_KEYS as readonly string[]).includes(profileKey) ? (profileKey as ProfileKey) : 'Blue',
    );

  const patternMeta = PATTERNS.find((entry) => entry.id === selectedPattern);
  const fieldMeta = FIELDS.find((entry) => entry.id === selectedField);

  const patternOptions = useMemo(
    () => PATTERNS.map((entry) => ({ value: entry.id, label: `${entry.label} · ${entry.kind.toUpperCase()}` })),
    [],
  );

  const loadPattern = async (id: string) => {
    try {
      await rpc('Field', 'LoadPattern', { pattern: id });
      push(`Loaded pattern ${PATTERNS.find((entry) => entry.id === id)?.label ?? id}.`, 'success');
    } catch (error) {
      push(error instanceof Error ? error.message : 'Could not load pattern', 'error');
    }
  };

  const savePattern = async () => {
    try {
      await rpc('Field', 'SavePattern', { pattern: selectedPattern });
      push(`Saved pattern ${selectedPattern}.`, 'success');
    } catch (error) {
      push(error instanceof Error ? error.message : 'Could not save pattern', 'error');
    }
  };

  const selectProfile = async (key: ProfileKey) => {
    try {
      await rpc('ProfileStudio', 'SelectProfile', { id: key });
    } catch (error) {
      push(error instanceof Error ? error.message : 'Could not select profile', 'error');
    }
  };

  const saveProfile = async () => {
    try {
      await rpc('ProfileStudio', 'SaveProfile', { id: profileKey });
      push(`Saved profile ${profileKey}.`, 'success');
    } catch (error) {
      push(error instanceof Error ? error.message : 'Could not save profile', 'error');
    }
  };

  const reloadProfile = async () => {
    try {
      await rpc('ProfileStudio', 'ReloadProfile', { id: profileKey });
      push(`Reloaded built-in baseline for ${profileKey}.`, 'info');
    } catch (error) {
      push(error instanceof Error ? error.message : 'Could not reload profile', 'error');
    }
  };

  return (
    <div className="np-tab-content">
      <div className="np-grid np-grid-2">
        <Card
          title="Fields & Lua Patterns"
          subtitle="Choose the active field and gather pattern. Lua sandbox budgets are enforced by the engine."
          icon={<Flower2 size={18} />}
          actions={
            <Badge tone={patternKind === 'lua' ? 'honey' : 'blue'} icon={<Layers size={12} />}>
              {patternKind.toUpperCase()}
            </Badge>
          }
        >
          <div className="np-field-selector" role="group" aria-label="Select gather field">
            {FIELDS.map((field) => (
              <Chip
                key={field.id}
                label={field.name}
                color={field.color}
                active={field.id === selectedField}
                onClick={() => setPath('settings.gather.field', field.id)}
                title={`Tier ${field.tier} field`}
              />
            ))}
          </div>
          <div className="np-pattern-row">
            <Field label="Gather pattern" className="np-grow">
              <div className="np-inline-input">
                <Select
                  aria-label="Gather pattern"
                  value={selectedPattern}
                  onChange={(value) => {
                    void loadPattern(value);
                  }}
                  options={patternOptions}
                />
                <button type="button" className="np-btn" onClick={() => void loadPattern(selectedPattern)}>
                  <RefreshCw size={14} aria-hidden="true" />
                  Load
                </button>
                <button type="button" className="np-btn" onClick={() => void savePattern()}>
                  <Save size={14} aria-hidden="true" />
                  Save
                </button>
              </div>
            </Field>
          </div>
          <div className="np-pattern-summary">
            <div>
              <p className="np-kicker">Active target</p>
              <p className="np-pattern-line">
                <strong>{fieldMeta?.name ?? fieldName(selectedField)}</strong>
                <span className="np-dim">·</span>
                <span>{patternMeta?.label ?? selectedPattern}</span>
                {patternMeta ? <Badge tone={patternMeta.kind === 'lua' ? 'honey' : 'blue'}>{patternMeta.kind}</Badge> : null}
              </p>
              <p className="np-hint">{patternMeta?.description ?? 'Pattern metadata unavailable.'}</p>
            </div>
            <div className="np-pattern-note">
              <Kbd>Lua 5.4</Kbd> sandbox strips os/io/debug/dofile and enforces step, sleep, recursion, and wall-time budgets.
            </div>
          </div>
        </Card>

        <Card
          title="Boosts"
          subtitle="Buff tokens the gatherer actively collects or consumes while moving."
          icon={<Zap size={18} />}
        >
          <div className="np-toggle-grid">
            {BOOST_IDS.map((id) => {
              const meta = getTokenClass(id);
              return (
                <Toggle
                  key={id}
                  label={meta?.label ?? id}
                  description={meta ? `${meta.defaultLifespan}s lifespan` : undefined}
                  checked={Boolean(boosts?.[id])}
                  onChange={(checked) => setPath(`settings.gather.boosts.${id}`, checked)}
                />
              );
            })}
          </div>
          <div className="np-note-row">
            <Badge tone="honey">{Object.values(boosts ?? {}).filter(Boolean).length} active</Badge>
            <span className="np-hint">Boost curves are tuned in Profile Studio.</span>
          </div>
        </Card>

        <Card
          title="Gather Settings"
          subtitle="Movement, token conversion, and per-field defaults."
          icon={<Gauge size={18} />}
          className="np-span-full"
        >
          <Tabs
            ariaLabel="Gather settings sections"
            variant="pill"
            active={settingsSection}
            onChange={setSettingsSection}
            tabs={[
              { id: 'general', label: 'General' },
              { id: 'conversion', label: 'Conversion' },
              { id: 'field_defaults', label: 'Field Defaults' },
            ]}
          />

          {settingsSection === 'general' ? (
            <div className="np-form-grid np-form-grid-2">
              <Slider
                label="Movement tick"
                value={gatherSettings.movementTickMs ?? 100}
                min={25}
                max={250}
                step={5}
                unit="ms"
                onChange={(value) => setPath('settings.gather.settings.movementTickMs', value)}
              />
              <Slider
                label="Max move distance"
                value={gatherSettings.maxMoveDistancePx ?? 900}
                min={200}
                max={1200}
                step={10}
                unit="px"
                onChange={(value) => setPath('settings.gather.settings.maxMoveDistancePx', value)}
              />
              <Slider
                label="Stuck timeout"
                value={gatherSettings.stuckTimeoutSecs ?? 30}
                min={5}
                max={120}
                step={5}
                unit="s"
                onChange={(value) => setPath('settings.gather.settings.stuckTimeoutSecs', value)}
              />
              <Slider
                label="Collect distance"
                value={gatherSettings.collectDistancePx ?? 140}
                min={60}
                max={300}
                step={5}
                unit="px"
                onChange={(value) => setPath('settings.gather.settings.collectDistancePx', value)}
              />
              <Field label="Field routing">
                <Select
                  aria-label="Field routing mode"
                  value={gatherSettings.fieldRoutingMode ?? 'nearest'}
                  onChange={(value) => setPath('settings.gather.settings.fieldRoutingMode', value)}
                  options={ROUTING_OPTIONS}
                />
              </Field>
              <div className="np-toggle-stack">
                <Toggle
                  label="Return to sprinkler"
                  description="Regroup at the nearest active sprinkler between bursts"
                  checked={gatherSettings.returnToSprinkler !== false}
                  onChange={(checked) => setPath('settings.gather.settings.returnToSprinkler', checked)}
                />
                <Toggle
                  label="Ultra mode"
                  description="Denser candidate scan (higher CPU, dry-run friendly)"
                  checked={Boolean(gatherSettings.ultraMode)}
                  onChange={(checked) => setPath('settings.gather.settings.ultraMode', checked)}
                />
              </div>
            </div>
          ) : null}

          {settingsSection === 'conversion' ? (
            <div className="np-form-grid np-form-grid-2">
              <div className="np-toggle-stack">
                <Toggle
                  label="Collect flames"
                  description="Path through red flame tokens"
                  checked={conversion.collectFlames !== false}
                  onChange={(checked) => setPath('settings.gather.conversion.collectFlames', checked)}
                />
                <Toggle
                  label="Convert flames"
                  description="Spend gathered flames on boosted collection"
                  checked={conversion.convertFlames !== false}
                  onChange={(checked) => setPath('settings.gather.conversion.convertFlames', checked)}
                />
                <Toggle
                  label="Collect duped tokens"
                  description="Chase rare duped tokens (3.6× default weight)"
                  checked={conversion.collectDupedTokens !== false}
                  onChange={(checked) => setPath('settings.gather.conversion.collectDupedTokens', checked)}
                />
                <Toggle
                  label="Collect precise marks"
                  description="Include crit-enabling marks in candidate scoring"
                  checked={conversion.collectPreciseMarks !== false}
                  onChange={(checked) => setPath('settings.gather.conversion.collectPreciseMarks', checked)}
                />
              </div>
              <div className="np-slider-stack">
                <Slider
                  label="Convert pollen threshold"
                  value={conversion.convertPollenThreshold ?? 250_000}
                  min={50_000}
                  max={1_000_000}
                  step={50_000}
                  formatValue={(value) => formatCompact(value)}
                  onChange={(value) => setPath('settings.gather.conversion.convertPollenThreshold', value)}
                />
                <Slider
                  label="Flame heat threshold"
                  value={conversion.flameHeatThreshold ?? 0.85}
                  min={0.2}
                  max={1}
                  step={0.05}
                  formatValue={(value) => value.toFixed(2)}
                  onChange={(value) => setPath('settings.gather.conversion.flameHeatThreshold', value)}
                />
              </div>
            </div>
          ) : null}

          {settingsSection === 'field_defaults' ? (
            <div className="np-form-grid np-form-grid-2">
              <Field label="Default pattern">
                <Select
                  aria-label="Default pattern"
                  value={fieldDefaults.defaultPattern ?? 'field_sweep'}
                  onChange={(value) => setPath('settings.gather.fieldDefaults.defaultPattern', value)}
                  options={patternOptions}
                />
              </Field>
              <Field label="Sprinkler type">
                <Select
                  aria-label="Sprinkler type"
                  value={fieldDefaults.sprinklerType ?? 'supreme'}
                  onChange={(value) => setPath('settings.gather.fieldDefaults.sprinklerType', value)}
                  options={SPRINKLER_OPTIONS}
                />
              </Field>
              <Toggle
                label="Auto plant"
                description="Plant a planter on arrival when a slot is free"
                checked={fieldDefaults.autoPlant !== false}
                onChange={(checked) => setPath('settings.gather.fieldDefaults.autoPlant', checked)}
              />
              <Toggle
                label="Collect ground tokens"
                description="Sweep low-value ground tokens while routing"
                checked={fieldDefaults.collectGroundTokens !== false}
                onChange={(checked) => setPath('settings.gather.fieldDefaults.collectGroundTokens', checked)}
              />
              <div className="np-form-actions np-span-full">
                <button
                  type="button"
                  className="np-btn"
                  onClick={() => push('Field defaults queued for all 15 fields.', 'success')}
                >
                  Apply to all fields
                </button>
                <span className="np-hint">Fields without an explicit override inherit these settings.</span>
              </div>
            </div>
          ) : null}
        </Card>
      </div>

      <Card
        title="AI Gather"
        subtitle="Weighted token scoring across 67 classes with five clean-room hive profiles."
        icon={<Sparkles size={18} />}
        actions={
          <div className="np-inline-actions">
            <Toggle
              hideLabel
              ariaLabel="Enable AI gather"
              checked={aiEnabled}
              onChange={(checked) => setPath('settings.gather.aiEnabled', checked)}
            />
            <span className="np-hint">AI gather {aiEnabled ? 'enabled' : 'disabled'}</span>
            <button type="button" className="np-btn np-btn-sm" onClick={() => void saveProfile()}>
              <Save size={13} aria-hidden="true" />
              Save profile
            </button>
            <button type="button" className="np-btn np-btn-sm np-btn-ghost" onClick={() => void reloadProfile()}>
              <RefreshCw size={13} aria-hidden="true" />
              Reload baseline
            </button>
          </div>
        }
      >
        <div className="np-profile-picker" role="group" aria-label="Hive profile">
          {PROFILE_KEYS.map((key) => {
            const profile = profiles?.[key];
            const active = key === profileKey;
            return (
              <button
                key={key}
                type="button"
                className={`np-profile-card${active ? ' is-active' : ''}`}
                aria-pressed={active}
                onClick={() => void selectProfile(key)}
              >
                <span className="np-profile-card-top">
                  <span className="np-profile-name">{key}</span>
                  <Badge tone={PROFILE_HIVE_TONE[profile?.hive ?? 'all'] ?? 'neutral'}>
                    {profile?.hive ?? 'all'}
                  </Badge>
                </span>
                <span className="np-profile-mode">{profile?.mode ?? 'balanced'}</span>
                <span className="np-profile-notes">{profile?.notes ?? getBaselineProfile(key).notes}</span>
              </button>
            );
          })}
        </div>

        {activeProfile ? (
          <div className="np-profile-details">
            <div className="np-profile-detail-item">
              <span className="np-kicker">Movement</span>
              <span>
                speed <strong>{activeProfile.tuning?.move_speed ?? 300}</strong> · hub radius{' '}
                <strong>{activeProfile.tuning?.hub_stud_radius ?? 8}</strong> studs · cluster{' '}
                <strong>{activeProfile.tuning?.cluster_radius ?? 16}</strong>
              </span>
            </div>
            <div className="np-profile-detail-item">
              <span className="np-kicker">Patterns</span>
              <span className="np-chip-row">
                {(activeProfile.patterns ?? []).map((pattern) => (
                  <Badge key={pattern} tone="honey">
                    {pattern}
                  </Badge>
                ))}
              </span>
            </div>
            <div className="np-profile-detail-item">
              <span className="np-kicker">Action rules</span>
              <span className="np-chip-row">
                {(activeProfile.action_rules ?? []).map((rule, index) => (
                  <Badge key={`${rule.label}-${index}`} tone="neutral" title={rule.detail}>
                    {rule.label}
                  </Badge>
                ))}
              </span>
            </div>
          </div>
        ) : null}

        <div className="np-ai-split">
          <div className="np-ai-weights">
            <div className="np-subsection-head">
              <h3 className="np-subsection-title">Token weights</h3>
              <Badge tone="honey">{TOKEN_CLASSES.length} classes</Badge>
            </div>
            <TokenWeightEditor profileKey={profileKey} />
          </div>
          <ScoreExplainer
            profile={activeProfile}
            profileKey={profileKey}
            sample={sample}
            onSampleChange={(patch) => {
              for (const [key, value] of Object.entries(patch)) {
                setPath(`settings.gather.ai.scoreSample.${key}`, value);
              }
            }}
          />
        </div>
      </Card>
    </div>
  );
}

function ScoreExplainer({
  profile,
  profileKey,
  sample,
  onSampleChange,
}: {
  profile: AiProfile;
  profileKey: string;
  sample: ScoreSample;
  onSampleChange: (patch: Partial<ScoreSample>) => void;
}) {
  const tokenId = sample.tokenId ?? 'pop_star';
  const ageSec = sample.ageSec ?? 4;
  const distanceStuds = sample.distanceStuds ?? 12;
  const clusterSize = sample.clusterSize ?? 4;
  const confidence = sample.confidence ?? 0.92;
  const meta = getTokenClass(tokenId) ?? TOKEN_CLASSES[0];

  const curves = (profile?.curves ?? {}) as Record<string, Curve>;
  const baseWeight = Number(profile?.base_token_weights?.[tokenId] ?? 1);
  const firstSeen = curves.first_seen_decay ? evaluateCurve(curves.first_seen_decay, ageSec) : 1;
  const urgency = curves.urgency_curve
    ? evaluateCurve(curves.urgency_curve, clamp(ageSec / Math.max(1, meta.defaultLifespan), 0, 1))
    : 0;
  const ageFactor = firstSeen * (1 + urgency);
  const travelPenalty = curves.travel_penalty
    ? evaluateCurve(curves.travel_penalty, distanceStuds / 3)
    : 0;
  const travelFactor = 1 - travelPenalty;
  const clusterFactor = 1 + (curves.cluster_curve ? evaluateCurve(curves.cluster_curve, clusterSize) : 0);
  const confidenceFactor = 0.5 + 0.5 * clamp(confidence, 0, 1);
  const finalScore = baseWeight * ageFactor * travelFactor * clusterFactor * confidenceFactor;

  const factors = [
    { label: 'Base weight', value: baseWeight, display: `${baseWeight.toFixed(2)}×`, hint: 'token class weight' },
    { label: 'Age × urgency', value: ageFactor, display: `${ageFactor.toFixed(2)}×`, hint: 'first-seen decay × (1 + urgency)' },
    { label: 'Travel', value: travelFactor, display: `${travelFactor.toFixed(2)}×`, hint: '1 − travel penalty' },
    { label: 'Cluster', value: clusterFactor, display: `${clusterFactor.toFixed(2)}×`, hint: '1 + cluster bonus' },
    { label: 'Confidence', value: confidenceFactor, display: `${confidenceFactor.toFixed(2)}×`, hint: '0.5 + 0.5 × confidence' },
  ];
  const maxFactor = Math.max(1, ...factors.map((factor) => factor.value));

  return (
    <aside className="np-score-explainer" aria-label="Live score explainer">
      <div className="np-subsection-head">
        <h3 className="np-subsection-title">
          <Calculator size={15} aria-hidden="true" /> Live score explainer
        </h3>
        <Badge tone="honey">weighted picker</Badge>
      </div>
      <p className="np-hint">
        Every candidate token is scored deterministically. The highest score wins the next movement target for{' '}
        <code>{profilePath(profileKey)}</code>.
      </p>

      <div className="np-score-token-row">
        <Field label="Candidate token">
          <Select
            aria-label="Candidate token"
            value={tokenId}
            onChange={(value) => onSampleChange({ tokenId: value })}
            options={TOKEN_OPTIONS}
          />
        </Field>
        <div className="np-score-token-meta">
          <span className="np-kicker">{meta.category.replace('_', ' ')}</span>
          <span className="np-score-token-name">{meta.label}</span>
          <span className="np-hint">
            default lifespan {meta.defaultLifespan}s{meta.highValue ? ' · high value' : ''}
            {meta.duped ? ' · duped' : ''}
          </span>
        </div>
      </div>

      <div className="np-score-sliders">
        <Slider
          label="Token age"
          value={ageSec}
          min={0}
          max={15}
          step={0.5}
          unit="s"
          compact
          onChange={(value) => onSampleChange({ ageSec: value })}
        />
        <Slider
          label="Distance"
          value={distanceStuds}
          min={0}
          max={60}
          step={1}
          unit="studs"
          compact
          onChange={(value) => onSampleChange({ distanceStuds: value })}
        />
        <Slider
          label="Cluster size"
          value={clusterSize}
          min={0}
          max={12}
          step={1}
          compact
          onChange={(value) => onSampleChange({ clusterSize: value })}
        />
        <Slider
          label="Detection confidence"
          value={confidence}
          min={0.5}
          max={1}
          step={0.01}
          formatValue={(value) => value.toFixed(2)}
          compact
          onChange={(value) => onSampleChange({ confidence: value })}
        />
      </div>

      <div className="np-score-result">
        <div>
          <p className="np-kicker">Final score</p>
          <p className="np-score-final" data-testid="score-final">
            {finalScore.toFixed(2)}
          </p>
        </div>
        <div className="np-score-delta">
          <Badge tone={finalScore >= baseWeight ? 'ok' : 'warn'}>
            {formatSigned(finalScore - baseWeight)} vs base
          </Badge>
          <span className="np-hint">Higher score = higher priority</span>
        </div>
      </div>

      <ul className="np-factor-list">
        {factors.map((factor) => (
          <li key={factor.label} className="np-factor-row">
            <span className="np-factor-label" title={factor.hint}>
              {factor.label}
            </span>
            <ProgressBar value={Math.min(factor.value, maxFactor)} max={maxFactor} tone="honey" size="sm" label={factor.label} />
            <span className="np-factor-value">{factor.display}</span>
          </li>
        ))}
      </ul>
      <div className="np-score-formula">
        <Activity size={14} aria-hidden="true" />
        <span>
          <strong>{finalScore.toFixed(2)}</strong> = {baseWeight.toFixed(2)} × {ageFactor.toFixed(2)} ×{' '}
          {travelFactor.toFixed(2)} × {clusterFactor.toFixed(2)} × {confidenceFactor.toFixed(2)}
        </span>
      </div>
      <div className="np-score-footer">
        <span className="np-hint">
          Tip: adjust weights in the list to the left — the explainer updates live from the store path.
        </span>
        <NumberInput
          ariaLabel="Token age seconds"
          value={ageSec}
          min={0}
          max={15}
          step={0.5}
          unit="s"
          inputSize="sm"
          onChange={(value) => onSampleChange({ ageSec: value })}
        />
      </div>
    </aside>
  );
}
