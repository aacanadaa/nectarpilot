import { useEffect, useMemo, useState } from 'react';
import {
  Activity,
  ChevronLeft,
  ChevronRight,
  FlaskConical,
  Pause,
  Play,
  RefreshCw,
  Save,
  ScanSearch,
  Sparkles,
} from 'lucide-react';
import { usePathValue } from '../lib/store';
import { useIpc } from '../lib/ipcContext';
import { useToast } from '../components/Toast';
import { CurveEditor } from '../components/CurveEditor';
import { TokenWeightEditor } from '../components/TokenWeightEditor';
import { Field, NumberInput, ProgressBar, Select } from '../components/controls';
import {
  ALL_PROFILE_CURVES,
  CURVE_LABELS,
  PROFILE_CURVE_GROUPS,
  PROFILE_KEYS,
  getBaselineProfile,
  profilePath,
  type AiProfile,
  type ProfileKey,
} from '../lib/profiles';
import { curveFormula, evaluateCurve } from '../lib/curves';
import type { Recording } from '../lib/mockState';
import { fieldName } from '../lib/planters';
import { formatNumber } from '../lib/format';

interface StudioState {
  activeProfile?: string;
  selectedCurve?: string;
  activeRecordingId?: string;
  selectedTick?: number;
}

const CATEGORY_COLORS: Record<string, string> = {
  standard: '#e5a123',
  buff: '#d98245',
  mark: '#b89cd0',
  blue: '#7eb2d1',
  red: '#df8c7a',
  colorless: '#a8a295',
  field_effect: '#7ab88a',
  special: '#e5b038',
  hazard: '#c98878',
  objective: '#78b0c9',
};

const TUNING_FIELDS: { key: keyof AiProfile['tuning']; label: string; step: number; min?: number; max?: number }[] = [
  { key: 'hub_stud_radius', label: 'Hub stud radius', step: 0.5, min: 1, max: 40 },
  { key: 'hub_wait_graph_clear_ms', label: 'Hub wait (graph clear)', step: 100, min: 0, max: 5000 },
  { key: 'idle_square_walk_edge_studs', label: 'Idle walk edge', step: 1, min: 4, max: 80 },
  { key: 'interrupt_chase_max_distance', label: 'Interrupt chase max', step: 1, min: 4, max: 80 },
  { key: 'move_speed', label: 'Move speed', step: 5, min: 100, max: 600 },
  { key: 'cluster_radius', label: 'Cluster radius', step: 1, min: 2, max: 48 },
  { key: 'match_confidence', label: 'Match confidence', step: 0.05, min: 0.1, max: 1 },
  { key: 'sprinkler_cooldown_secs', label: 'Sprinkler cooldown', step: 0.5, min: 0, max: 30 },
];

const CATEGORY_CLASS: Record<string, string> = {
  standard: 'is-honey',
  buff: 'is-warn',
  mark: 'is-violet',
  blue: 'is-blue',
  red: 'is-red',
  colorless: 'is-neutral',
  field_effect: 'is-ok',
  special: 'is-honey',
  hazard: 'is-danger',
  objective: 'is-blue',
};

export function StudioWindow() {
  const { rpc, setPath, status: ipcStatus } = useIpc();
  const { push } = useToast();
  const studio = usePathValue<StudioState>('state.studio', {});
  const profiles = usePathValue<Record<string, AiProfile>>('settings.profiles', {});
  const recordings = usePathValue<Recording[]>('pathtest.recordings', []);
  const [busy, setBusy] = useState<string | null>(null);

  const profileKey = studio.activeProfile ?? 'Blue';
  const isBuiltIn = (PROFILE_KEYS as readonly string[]).includes(profileKey);
  const profile: AiProfile =
    profiles?.[profileKey] ?? getBaselineProfile(isBuiltIn ? (profileKey as ProfileKey) : 'Blue');
  const curveName =
    studio.selectedCurve && (profile.curves ?? {})[studio.selectedCurve]
      ? studio.selectedCurve
      : ALL_PROFILE_CURVES[0];
  const curve = profile.curves?.[curveName] ?? getBaselineProfile('Blue').curves[ALL_PROFILE_CURVES[0]];
  const curvePath = `${profilePath(profileKey, 'curves')}.${curveName}`;

  const recordingList = Array.isArray(recordings) ? recordings : [];
  const activeRecording =
    recordingList.find((entry) => entry.id === studio.activeRecordingId) ?? recordingList[0] ?? null;
  const tickCount = activeRecording?.ticks?.length ?? 0;
  const selectedTick = Math.max(0, Math.min(Math.max(0, tickCount - 1), Math.round(studio.selectedTick ?? 0)));
  const tick = activeRecording?.ticks?.[selectedTick] ?? null;

  const [playing, setPlaying] = useState(false);
  const [pickedDetectionId, setPickedDetectionId] = useState<string | null>(null);
  const [evalX, setEvalX] = useState(10);

  useEffect(() => {
    setPickedDetectionId(null);
  }, [selectedTick, activeRecording?.id]);

  useEffect(() => {
    if (!playing) return undefined;
    if (!activeRecording || selectedTick >= tickCount - 1) {
      setPlaying(false);
      return undefined;
    }
    const timer = setTimeout(() => {
      setPath('state.studio.selectedTick', selectedTick + 1);
    }, 750);
    return () => clearTimeout(timer);
  }, [playing, activeRecording, selectedTick, tickCount, setPath]);

  const run = async (key: string, action: () => Promise<unknown>, message?: string) => {
    if (busy) return;
    setBusy(key);
    try {
      await action();
      if (message) push(message, 'success');
    } catch (error) {
      push(error instanceof Error ? error.message : 'Studio action failed', 'error');
    } finally {
      setBusy(null);
    }
  };

  const selectProfile = (key: string) => {
    setPlaying(false);
    void run('select', () => rpc('ProfileStudio', 'SelectProfile', { id: key }), `Editing profile ${key}.`);
  };

  const selectedDetection = useMemo(() => {
    if (!tick) return null;
    return (
      tick.detections.find((detection) => detection.id === pickedDetectionId) ??
      tick.detections.find((detection) => detection.chosen) ??
      tick.detections[0] ??
      null
    );
  }, [tick, pickedDetectionId]);

  const selectedScore = useMemo(() => {
    if (!tick || !selectedDetection) return null;
    return tick.scores.find((score) => score.detectionId === selectedDetection.id) ?? null;
  }, [tick, selectedDetection]);

  const profileOptions = Array.from(new Set([...PROFILE_KEYS, ...Object.keys(profiles ?? {})])).map((key) => ({
    key,
    label: profiles?.[key]?.name ?? key,
  }));

  return (
    <div className="np-window np-studio-window" data-window="studio">
      <header className="np-window-header">
        <div className="np-window-title">
          <span className="np-brand-mark np-brand-mark-sm" aria-hidden="true">
            <FlaskConical size={24} />
          </span>
          <div>
            <h1 className="np-window-heading">Profile Studio &amp; Test Bench</h1>
            <p className="np-window-subtitle">
              Interactive curve editor · 67-class token weights · tick-by-tick recording overlay
            </p>
          </div>
        </div>
        <div className="np-window-header-actions">
          <span className={`np-status-text ${ipcStatus.offline ? 'is-honey' : 'is-ok'}`} title={ipcStatus.detail}>
            <span className="np-status-dot" aria-hidden="true" />
            {ipcStatus.offline ? 'Offline Preview (Dry-Run)' : 'Live studio link'}
          </span>
          <a className="np-btn np-btn-sm" href="./" target="_blank" rel="noopener noreferrer">
            Open Main Window
          </a>
        </div>
      </header>

      <div className="np-studio-toolbar">
        <Field label="Profile" className="np-studio-profile-select">
          <Select
            aria-label="Studio profile"
            value={profileKey}
            onChange={selectProfile}
            options={profileOptions.map((entry) => ({ value: entry.key, label: `${entry.key}: ${entry.label}` }))}
          />
        </Field>
        <div className="np-inline-actions">
          <button
            type="button"
            className="np-btn np-btn-primary"
            disabled={busy !== null}
            onClick={() => void run('save', () => rpc('ProfileStudio', 'SaveProfile', { id: profileKey }), `Profile ${profileKey} saved.`)}
          >
            <Save size={14} aria-hidden="true" /> Save profile
          </button>
          <button
            type="button"
            className="np-btn"
            disabled={busy !== null}
            onClick={() => void run('apply', () => rpc('ProfileStudio', 'SelectProfile', { id: profileKey }), `Profile ${profileKey} applied (dry-run).`)}
          >
            <Sparkles size={14} aria-hidden="true" /> Apply to live (dry-run)
          </button>
          <button
            type="button"
            className="np-btn np-btn-ghost"
            disabled={busy !== null}
            onClick={() => void run('reload', () => rpc('ProfileStudio', 'ReloadProfile', { id: profileKey }), `Profile ${profileKey} reloaded from baseline.`)}
          >
            <RefreshCw size={14} aria-hidden="true" /> Reload baseline
          </button>
        </div>
        <div className="np-studio-profile-meta">
          <span className="np-meta-text np-meta-blue">{profile.hive} hive</span>
          <span className="np-meta-text">{profile.mode}</span>
          <span className="np-hint">{profile.notes}</span>
        </div>
      </div>

      <div className="np-studio-grid">
        <section className="np-card" aria-label="Curve editor">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <Activity size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Curve editor</h2>
                <p className="np-card-subtitle">
                  Linear, exponential, and piecewise curves drive urgency, decay, travel, and buff value.
                </p>
              </div>
            </div>
            <code className="np-curve-path">{curvePath}</code>
          </header>
          <div className="np-card-body">
            <div className="np-curve-picker" role="group" aria-label="Curve selector">
              {PROFILE_CURVE_GROUPS.map((group) => (
                <div key={group.id} className="np-curve-group">
                  <p className="np-kicker">{group.label}</p>
                  <div className="np-curve-chip-row">
                    {group.curves.map((name) => (
                      <button
                        key={name}
                        type="button"
                        className={`np-curve-chip${name === curveName ? ' is-active' : ''}`}
                        aria-pressed={name === curveName}
                        onClick={() => setPath('state.studio.selectedCurve', name)}
                      >
                        {CURVE_LABELS[name] ?? name}
                      </button>
                    ))}
                  </div>
                </div>
              ))}
            </div>

            <CurveEditor
              curve={curve}
              onChange={(next) => setPath(curvePath, next)}
              xDomain={[0, 30]}
              yDomain={[0, 1.6]}
            />

            <div className="np-eval-strip">
              <div className="np-eval-head">
                <p className="np-kicker">Evaluate</p>
                <code>{curveFormula(curve)}</code>
              </div>
              <div className="np-eval-row">
                <Field label="x">
                  <NumberInput ariaLabel="Evaluate curve at x" value={evalX} min={0} max={30} step={0.5} inputSize="sm" onChange={setEvalX} />
                </Field>
                <div className="np-eval-result">
                  <span className="np-kicker">y = f({evalX})</span>
                  <strong data-testid="curve-eval-result">{evalCurveValue(curve, evalX)}</strong>
                </div>
              </div>
              <div className="np-eval-points">
                {[0, 5, 10, 15, 20, 30].map((x) => (
                  <button
                    key={x}
                    type="button"
                    className={`np-eval-point${evalX === x ? ' is-active' : ''}`}
                    onClick={() => setEvalX(x)}
                  >
                    <span>x={x}</span>
                    <strong>{evalCurveValue(curve, x)}</strong>
                  </button>
                ))}
              </div>
            </div>
          </div>
        </section>

        <div className="np-studio-side">
          <section className="np-card" aria-label="Token weights">
            <header className="np-card-header">
              <div className="np-card-heading">
                <span className="np-card-icon" aria-hidden="true">
                  <Sparkles size={17} />
                </span>
                <div>
                  <h2 className="np-card-title">Token weights · {profileKey}</h2>
                  <p className="np-card-subtitle">All 67 classes matched to nectarpilot-core IDs.</p>
                </div>
              </div>
              <span className="np-meta-text">67 classes</span>
            </header>
            <div className="np-card-body">
              <TokenWeightEditor profileKey={profileKey} compact />
            </div>
          </section>

          <section className="np-card" aria-label="Tuning and action rules">
            <header className="np-card-header">
              <div className="np-card-heading">
                <span className="np-card-icon" aria-hidden="true">
                  <ScanSearch size={17} />
                </span>
                <div>
                  <h2 className="np-card-title">Tuning &amp; action rules</h2>
                  <p className="np-card-subtitle">Movement thresholds and rule ordering for this profile.</p>
                </div>
              </div>
            </header>
            <div className="np-card-body">
              <div className="np-tuning-grid">
                {TUNING_FIELDS.map((field) => {
                  const value = Number(profile.tuning?.[field.key] ?? 0);
                  return (
                    <Field key={field.key} label={field.label}>
                      <NumberInput
                        ariaLabel={field.label}
                        value={value}
                        step={field.step}
                        min={field.min}
                        max={field.max}
                        inputSize="sm"
                        onChange={(next) =>
                          setPath(`${profilePath(profileKey, 'tuning')}.${field.key}`, next)
                        }
                      />
                    </Field>
                  );
                })}
              </div>
              <div className="np-field-block">
                <p className="np-kicker">Action rules</p>
                <ol className="np-rule-list">
                  {(profile.action_rules ?? []).map((rule, index) => (
                    <li key={`${rule.label}-${index}`} className="np-rule-item">
                      <span className="np-rule-index">{index + 1}</span>
                      <div>
                        <strong>{rule.label}</strong>
                        {rule.detail ? <p className="np-hint">{rule.detail}</p> : null}
                      </div>
                      <span className="np-meta-text">{rule.type.replace(/_/g, ' ')}</span>
                    </li>
                  ))}
                </ol>
              </div>
              <div className="np-field-block">
                <p className="np-kicker">Patterns</p>
                <p className="np-hint">
                  {(profile.patterns ?? []).join(' · ')}
                </p>
              </div>
            </div>
          </section>
        </div>
      </div>

      <section className="np-card np-testbench" aria-label="Test Bench">
        <header className="np-card-header">
          <div className="np-card-heading">
            <span className="np-card-icon" aria-hidden="true">
              <FlaskConical size={17} />
            </span>
            <div>
              <h2 className="np-card-title">Test Bench</h2>
              <p className="np-card-subtitle">
                Load a recording, scrub tick by tick, and inspect bounding boxes with the full score breakdown.
              </p>
            </div>
          </div>
          <div className="np-inline-actions">
            <Select
              aria-label="Recording loader"
              value={activeRecording?.id ?? ''}
              onChange={(value) => {
                setPlaying(false);
                setPath('state.studio.activeRecordingId', value);
                setPath('state.studio.selectedTick', 0);
                setPickedDetectionId(null);
              }}
              options={recordingList.map((entry) => ({
                value: entry.id,
                label: `${entry.name} · ${entry.tickCount} ticks · ${entry.profile}`,
              }))}
              className="np-select-sm"
            />
            <span className="np-meta-text">{recordingList.length} recordings</span>
          </div>
        </header>
        <div className="np-card-body">
          {!activeRecording || !tick ? (
            <p className="np-hint">No Test Bench recordings loaded.</p>
          ) : (
            <>
              <div className="np-testbench-meta">
                <div className="np-testbench-meta-line">
                  <span className="np-kicker">Recording</span>
                  <strong>{activeRecording.name}</strong>
                  <span className="np-hint">
                    · {fieldName(activeRecording.field)} · {activeRecording.fps} fps · {activeRecording.tickCount} ticks
                  </span>
                </div>
                <p className="np-hint">{activeRecording.notes}</p>
              </div>

              <div className="np-testbench-controls">
                <button
                  type="button"
                  className="np-btn np-btn-sm"
                  aria-label="Previous tick"
                  disabled={selectedTick <= 0}
                  onClick={() => {
                    setPlaying(false);
                    setPath('state.studio.selectedTick', Math.max(0, selectedTick - 1));
                  }}
                >
                  <ChevronLeft size={14} aria-hidden="true" /> Prev
                </button>
                <button
                  type="button"
                  className="np-btn np-btn-sm np-btn-primary"
                  aria-label={playing ? 'Pause recording playback' : 'Play recording'}
                  onClick={() => {
                    if (!playing && selectedTick >= tickCount - 1) setPath('state.studio.selectedTick', 0);
                    setPlaying((value) => !value);
                  }}
                >
                  {playing ? <Pause size={14} aria-hidden="true" /> : <Play size={14} aria-hidden="true" />}
                  {playing ? 'Pause' : 'Play'}
                </button>
                <button
                  type="button"
                  className="np-btn np-btn-sm"
                  aria-label="Next tick"
                  disabled={selectedTick >= tickCount - 1}
                  onClick={() => {
                    setPlaying(false);
                    setPath('state.studio.selectedTick', Math.min(tickCount - 1, selectedTick + 1));
                  }}
                >
                  Next <ChevronRight size={14} aria-hidden="true" />
                </button>
                <input
                  type="range"
                  className="np-slider np-tick-slider"
                  min={0}
                  max={Math.max(0, tickCount - 1)}
                  step={1}
                  value={selectedTick}
                  aria-label="Scrub recording tick"
                  aria-valuetext={`Tick ${selectedTick + 1} of ${tickCount}`}
                  onChange={(event) => {
                    setPlaying(false);
                    setPath('state.studio.selectedTick', Number(event.target.value));
                  }}
                />
                <span className="np-tick-readout" data-testid="tick-readout">
                  Tick <strong>{selectedTick + 1}</strong> / {tickCount} · t={tick.t}s · frame {tick.frameTimeMs}ms
                </span>
              </div>

              <div className="np-tick-strip" role="group" aria-label="Tick timeline">
                {activeRecording.ticks.map((entry) => (
                  <button
                    key={entry.index}
                    type="button"
                    className={`np-tick-dot${entry.index === selectedTick ? ' is-active' : ''}${entry.detections.some((d) => d.chosen) ? ' has-target' : ''}`}
                    aria-label={`Jump to tick ${entry.index + 1}`}
                    aria-pressed={entry.index === selectedTick}
                    title={`Tick ${entry.index + 1} · ${entry.detections.length} detections`}
                    onClick={() => {
                      setPlaying(false);
                      setPath('state.studio.selectedTick', entry.index);
                    }}
                  />
                ))}
              </div>

              <div className="np-testbench-grid">
                <div className="np-testbench-stage">
                  <svg
                    viewBox="0 0 640 360"
                    className="np-stage-svg"
                    role="img"
                    aria-label={`Detection overlay for tick ${selectedTick + 1}, ${tick.detections.length} detections`}
                  >
                    <defs>
                      <linearGradient id="np-stage-bg" x1="0" y1="0" x2="1" y2="1">
                        <stop offset="0%" stopColor="var(--stage-bg-1)" />
                        <stop offset="100%" stopColor="var(--stage-bg-2)" />
                      </linearGradient>
                    </defs>
                    <rect x={0} y={0} width={640} height={360} fill="url(#np-stage-bg)" rx={12} />
                    {Array.from({ length: 9 }, (_, index) => (
                      <line
                        key={`v-${index}`}
                        x1={index * 80}
                        x2={index * 80}
                        y1={0}
                        y2={360}
                        className="np-stage-grid"
                      />
                    ))}
                    {Array.from({ length: 6 }, (_, index) => (
                      <line
                        key={`h-${index}`}
                        x1={0}
                        x2={640}
                        y1={index * 72}
                        y2={index * 72}
                        className="np-stage-grid"
                      />
                    ))}
                    <text x={16} y={24} className="np-stage-label">
                      Test bench · {fieldName(activeRecording.field)} · Tick {selectedTick + 1}
                    </text>
                    <text x={624} y={24} textAnchor="end" className="np-stage-label">
                      {tick.frameTimeMs} ms · {activeRecording.fps} fps
                    </text>

                    {tick.detections.map((detection) => {
                      const [x, y, w, h] = detection.bbox;
                      const isSelected = selectedDetection?.id === detection.id;
                      const color = detection.chosen
                        ? 'var(--honey-strong)'
                        : CATEGORY_COLORS[detection.category] ?? '#9aa4b2';
                      return (
                        <g
                          key={detection.id}
                          className={`np-stage-detection${isSelected ? ' is-selected' : ''}${detection.chosen ? ' is-chosen' : ''}`}
                          onClick={() => setPickedDetectionId(detection.id)}
                          role="button"
                          tabIndex={0}
                          aria-label={`${detection.label} detection, confidence ${detection.confidence.toFixed(2)}, score ${detection.finalScore.toFixed(2)}${detection.chosen ? ', chosen target' : ''}`}
                          onKeyDown={(event) => {
                            if (event.key === 'Enter' || event.key === ' ') {
                              event.preventDefault();
                              setPickedDetectionId(detection.id);
                            }
                          }}
                        >
                          <rect
                            x={x}
                            y={y}
                            width={w}
                            height={h}
                            rx={4}
                            fill={color}
                            fillOpacity={detection.chosen ? 0.16 : 0.08}
                            stroke={color}
                            strokeWidth={detection.chosen ? 3 : 2}
                            strokeDasharray={isSelected && !detection.chosen ? '5 4' : undefined}
                          />
                          <rect
                            x={x}
                            y={Math.max(2, y - 17)}
                            width={Math.min(180, Math.max(w, (detection.label.length + (detection.chosen ? 2 : 0) + 5) * 6.0 + 10))}
                            height={16}
                            rx={3}
                            fill={color}
                            fillOpacity={0.94}
                          />
                          <text x={x + 4} y={Math.max(13, y - 5)} className="np-stage-det-label">
                            {detection.chosen ? '★ ' : ''}
                            {detection.label} {detection.confidence.toFixed(2)}
                          </text>
                          {detection.chosen ? (
                            <text x={x + w / 2} y={y + h + 14} textAnchor="middle" className="np-stage-target">
                              TARGET · {detection.finalScore.toFixed(2)}
                            </text>
                          ) : null}
                        </g>
                      );
                    })}
                  </svg>
                  <div className="np-stage-legend" aria-label="Category legend">
                    {Object.entries(CATEGORY_COLORS).map(([category, color]) => (
                      <span key={category} className="np-legend-item">
                        <span className="np-legend-swatch" style={{ background: color }} aria-hidden="true" />
                        {category.replace('_', ' ')}
                      </span>
                    ))}
                  </div>
                </div>

                <div className="np-testbench-breakdown">
                  <div className="np-subsection-head">
                    <h3 className="np-subsection-title">Score breakdown</h3>
                    <span className={`np-status-text ${selectedDetection?.chosen ? 'is-honey' : 'is-neutral'}`}>
                      {selectedDetection?.chosen ? 'Chosen target' : 'Candidate'}
                    </span>
                  </div>
                  {selectedDetection && selectedScore ? (
                    <>
                      <div className="np-detection-picked">
                        <div>
                          <strong>{selectedDetection.label}</strong>
                          <code>{selectedDetection.classId}</code>
                        </div>
                        <span className={`np-status-text ${CATEGORY_CLASS[selectedDetection.category] ?? 'is-neutral'}`}>
                          {selectedDetection.category.replace('_', ' ')}
                        </span>
                        <span className="np-hint">confidence {selectedDetection.confidence.toFixed(2)}</span>
                      </div>
                      <div className="np-score-final-line">
                        <span className="np-kicker">Final score</span>
                        <strong data-testid="breakdown-final-score">{selectedScore.finalScore.toFixed(2)}</strong>
                        <span className="np-hint">vs {formatNumber(tick.scores.length)} candidates in this tick</span>
                      </div>
                      <ul className="np-breakdown-list">
                        {[
                          ['Base weight', selectedScore.baseWeight],
                          ['Age factor', selectedScore.ageFactor],
                          ['Travel factor', selectedScore.travelFactor],
                          ['Cluster factor', selectedScore.clusterFactor],
                          ['Confidence factor', selectedScore.confidenceFactor],
                        ].map(([label, value]) => (
                          <li key={String(label)} className="np-breakdown-row">
                            <span>{label}</span>
                            <ProgressBar
                              value={Number(value)}
                              max={Math.max(1, selectedScore.baseWeight, selectedScore.ageFactor, selectedScore.travelFactor, selectedScore.clusterFactor, selectedScore.confidenceFactor)}
                              tone="honey"
                              size="sm"
                              label={String(label)}
                            />
                            <strong>{Number(value).toFixed(2)}×</strong>
                          </li>
                        ))}
                      </ul>
                      <code className="np-breakdown-formula">
                        {selectedScore.finalScore.toFixed(2)} = {selectedScore.baseWeight.toFixed(2)} ×{' '}
                        {selectedScore.ageFactor.toFixed(2)} × {selectedScore.travelFactor.toFixed(2)} ×{' '}
                        {selectedScore.clusterFactor.toFixed(2)} × {selectedScore.confidenceFactor.toFixed(2)}
                      </code>
                    </>
                  ) : (
                    <p className="np-hint">Click a bounding box in the overlay to inspect its score.</p>
                  )}

                  <div className="np-subsection-head np-candidates-head">
                    <h3 className="np-subsection-title">Tick candidates</h3>
                    <span className="np-meta-text">{tick.detections.length} boxes</span>
                  </div>
                  <ul className="np-candidate-list">
                    {tick.detections.map((detection) => (
                      <li key={detection.id}>
                        <button
                          type="button"
                          className={`np-candidate-btn${selectedDetection?.id === detection.id ? ' is-active' : ''}`}
                          aria-pressed={selectedDetection?.id === detection.id}
                          onClick={() => setPickedDetectionId(detection.id)}
                        >
                          <span className="np-candidate-swatch" style={{ background: CATEGORY_COLORS[detection.category] ?? '#9aa4b2' }} aria-hidden="true" />
                          <span className="np-candidate-name">
                            {detection.label}
                            {detection.chosen ? <span className="np-meta-text np-meta-accent">target</span> : null}
                          </span>
                          <span className="np-candidate-score">{detection.finalScore.toFixed(2)}</span>
                        </button>
                      </li>
                    ))}
                  </ul>
                </div>
              </div>
            </>
          )}
        </div>
      </section>
    </div>
  );
}

function evalCurveValue(curve: AiProfile['curves'][string], x: number): string {
  return evaluateCurve(curve, x).toFixed(3);
}
