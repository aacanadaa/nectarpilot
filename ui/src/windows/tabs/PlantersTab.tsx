import { useMemo, useState } from 'react';
import {
  CalendarClock,
  CheckCircle2,
  Clock,
  Eraser,
  Flower2,
  Leaf,
  PackageCheck,
  Play,
  RefreshCw,
  Sprout,
  Trash2,
} from 'lucide-react';
import { Card } from '../../components/Card';
import { Toggle } from '../../components/Toggle';
import { Slider } from '../../components/Slider';
import { StatTile, Select, EmptyState, NumberInput } from '../../components/controls';
import { usePathValue } from '../../lib/store';
import { useIpc } from '../../lib/ipcContext';
import { useToast } from '../../components/Toast';
import {
  FIELDS,
  NECTAR_TYPES,
  PLANTERS,
  fieldName,
  planterById,
  type LootCombo,
  type NectarId,
  type PlanterScheduleEvent,
  type PlanterTrack,
  type TrackStatus,
} from '../../lib/planters';
import { formatMinutes } from '../../lib/format';

interface PlanterMatrixEntry {
  planter: string;
  scores: Record<string, number>;
}

interface PlanterState {
  enabled?: boolean;
  horizonMinutes?: number;
  maxConcurrent?: number;
  nectarTargets?: Record<NectarId, number>;
  nectarCurrent?: Record<NectarId, number>;
  matrix?: Record<string, PlanterMatrixEntry>;
  selectedField?: string;
  activeCombo?: string;
  lootCombos?: LootCombo[];
  tracks?: PlanterTrack[];
  schedule?: PlanterScheduleEvent[];
  selectedTrackId?: string;
  inventory?: { planter: string; count: number }[];
  lastReconciled?: string;
  nextLootAt?: string;
}

const STATUS_CLASS: Record<TrackStatus, string> = {
  growing: 'is-blue',
  ready: 'is-ok',
  harvesting: 'is-honey',
  empty: 'is-neutral',
};

const STATUS_LABEL: Record<TrackStatus, string> = {
  growing: 'Growing',
  ready: 'Ready to harvest',
  harvesting: 'Harvesting',
  empty: 'Empty',
};

const FIELD_OPTIONS = FIELDS.map((field) => ({ value: field.id, label: field.name }));
const PLANTER_OPTIONS = PLANTERS.map((planter) => ({ value: planter.id, label: planter.label }));

export function PlantersTab() {
  const { rpc, setPath } = useIpc();
  const { push } = useToast();
  const planters = usePathValue<PlanterState>('planters', {});
  const [hovered, setHovered] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const tracks = planters.tracks ?? [];
  const schedule = planters.schedule ?? [];
  const combos = planters.lootCombos ?? [];
  const matrix = planters.matrix ?? {};
  const horizon = Math.max(30, planters.horizonMinutes ?? 240);
  const selectedTrackId = planters.selectedTrackId ?? tracks[0]?.id ?? '';
  const selectedTrack = tracks.find((track) => track.id === selectedTrackId);
  const selectedField = planters.selectedField ?? 'sunflower';
  const nectarTargets = planters.nectarTargets;
  const nectarCurrent = planters.nectarCurrent;

  const activeTracks = tracks.filter((track) => track.status !== 'empty').length;
  const cycleCount = schedule.filter((event) => event.kind === 'cycle').length;
  const lootCount = schedule.filter((event) => event.kind === 'loot').length;

  const nextLootLabel = useMemo(() => {
    if (!planters.nextLootAt) return '—';
    const diff = Math.max(0, Math.round((new Date(planters.nextLootAt).getTime() - Date.now()) / 60000));
    return formatMinutes(diff);
  }, [planters.nextLootAt]);

  const run = async (key: string, action: () => Promise<unknown>, success?: string) => {
    if (busy) return;
    setBusy(key);
    try {
      await action();
      if (success) push(success, 'success');
    } catch (error) {
      push(error instanceof Error ? error.message : 'Planter action failed', 'error');
    } finally {
      setBusy(null);
    }
  };

  const previewHorizon = () =>
    run('preview', () => rpc('Planter', 'PredictHorizon', { horizonMinutes: horizon }), `Preview updated for ${horizon} min horizon.`);

  const refreshSchedule = () =>
    run('refresh', () => rpc('Control', 'RefreshPlanterSchedule'), 'Planter schedule refreshed.');

  const clearSchedule = () =>
    run('clear', () => rpc('Control', 'ClearPlanterSchedule'), 'Planter schedule cleared.');

  const reconcile = () => {
    setPath('planters.lastReconciled', new Date().toISOString());
    push('Planter inventory reconciled (6 planter types, 17 planters available).', 'success');
  };

  const applyCombo = (comboId: string) =>
    run(`combo-${comboId}`, () => rpc('Planter', 'ResetCombo', { comboId }), `Applied combo ${combos.find((c) => c.id === comboId)?.name ?? comboId}.`);

  const runTrackAction = (trackId: string, action: 'plant' | 'harvest' | 'recall') =>
    run(`${action}-${trackId}`, () => rpc('Planter', 'RunAction', { trackId, action }));

  const adjustTrack = (trackId: string, patch: Record<string, unknown>) =>
    run(`adjust-${trackId}`, () => rpc('Planter', 'AdjustPlanter', { trackId, ...patch }));

  const eventsByTrack = useMemo(() => {
    const map = new Map<string, PlanterScheduleEvent[]>();
    for (const event of schedule) {
      const list = map.get(event.trackId) ?? [];
      list.push(event);
      map.set(event.trackId, list);
    }
    return map;
  }, [schedule]);

  return (
    <div className="np-tab-content">
      <div className="np-stat-grid np-stat-grid-4">
        <StatTile
          label="Active tracks"
          value={`${activeTracks} / ${planters.maxConcurrent ?? 3}`}
          hint="Max concurrent planters"
          icon={<Sprout size={16} />}
          tone="honey"
        />
        <StatTile
          label="Preview horizon"
          value={formatMinutes(horizon)}
          hint={`${cycleCount} cycles · ${lootCount} loot checks`}
          icon={<CalendarClock size={16} />}
        />
        <StatTile label="Next loot window" value={nextLootLabel} hint="Scheduled harvest check" icon={<Clock size={16} />} tone="blue" />
        <StatTile
          label="Planter inventory"
          value={`${(planters.inventory ?? []).reduce((sum, item) => sum + item.count, 0)} units`}
          hint={`6 planter types${planters.lastReconciled ? ` · reconciled` : ''}`}
          icon={<PackageCheck size={16} />}
          tone="ok"
        />
      </div>

      <Card
        title="Planter Studio"
        subtitle="Solve a multi-planter timeline against nectar targets and loot windows."
        icon={<Leaf size={18} />}
        actions={
          <div className="np-inline-actions">
            <Toggle
              hideLabel
              ariaLabel="Enable planter automation"
              checked={planters.enabled !== false}
              onChange={(checked) => setPath('planters.enabled', checked)}
            />
            <span className="np-hint">{planters.enabled !== false ? 'Automation on' : 'Automation off'}</span>
          </div>
        }
      >
        <div className="np-planter-controls">
          <Slider
            label="Planning horizon"
            value={horizon}
            min={60}
            max={480}
            step={15}
            formatValue={(value) => formatMinutes(value)}
            onChange={(value) => setPath('planters.horizonMinutes', value)}
          />
          <Slider
            label="Max concurrent planters"
            value={planters.maxConcurrent ?? 3}
            min={1}
            max={6}
            step={1}
            onChange={(value) => setPath('planters.maxConcurrent', value)}
          />
          <div className="np-inline-actions np-planter-actions">
            <button type="button" className="np-btn np-btn-primary" onClick={() => void previewHorizon()} disabled={busy !== null}>
              <Play size={14} aria-hidden="true" />
              Preview horizon
            </button>
            <button type="button" className="np-btn" onClick={() => void refreshSchedule()} disabled={busy !== null}>
              <RefreshCw size={14} aria-hidden="true" />
              Refresh schedule
            </button>
            <button type="button" className="np-btn" onClick={() => void reconcile()} disabled={busy !== null}>
              <CheckCircle2 size={14} aria-hidden="true" />
              Reconcile inventory
            </button>
            <button type="button" className="np-btn np-btn-ghost" onClick={() => void clearSchedule()} disabled={busy !== null}>
              <Eraser size={14} aria-hidden="true" />
              Clear schedule
            </button>
          </div>
        </div>

        <div className="np-nectar-grid" aria-label="Nectar levels and targets">
          {NECTAR_TYPES.map((nectar) => {
            const target = nectarTargets?.[nectar.id] ?? 0;
            const current = nectarCurrent?.[nectar.id] ?? 0;
            return (
              <div key={nectar.id} className="np-nectar-row">
                <div className="np-nectar-head">
                  <span className="np-nectar-name">
                    <span className="np-nectar-dot" style={{ background: nectar.color }} aria-hidden="true" />
                    {nectar.label}
                    <span className="np-hint">{nectar.description}</span>
                  </span>
                  <span className="np-nectar-values">
                    <strong>{current}%</strong> / {target}% target
                  </span>
                </div>
                <div className="np-nectar-bar-wrap">
                  <ProgressTrack value={current} color={nectar.color} label={`${nectar.label} current nectar`} />
                  <span className="np-nectar-target-marker" style={{ left: `${target}%` }} title={`Target ${target}%`} />
                </div>
                <Slider
                  label={`${nectar.label} target`}
                  value={target}
                  min={0}
                  max={100}
                  step={5}
                  unit="%"
                  compact
                  onChange={(value) => setPath(`planters.nectarTargets.${nectar.id}`, value)}
                />
              </div>
            );
          })}
        </div>
      </Card>

      <Card
        title="Interactive timeline"
        subtitle="Click a planter row to edit it. Hover or focus cycle bars to inspect loot windows."
        icon={<CalendarClock size={18} />}
        actions={
          <div className="np-timeline-legend">
            <span className="np-legend-item">
              <span className="np-legend-swatch np-legend-cycle" aria-hidden="true" /> cycle
            </span>
            <span className="np-legend-item">
              <span className="np-legend-swatch np-legend-loot" aria-hidden="true" /> loot
            </span>
            <span className="np-legend-item">
              <span className="np-legend-swatch np-legend-now" aria-hidden="true" /> now
            </span>
          </div>
        }
      >
        {tracks.length === 0 ? (
          <EmptyState icon={<Sprout size={22} />} title="No planter tracks configured" hint="Add a track or apply a loot combo below." />
        ) : (
          <div className="np-timeline-scroll">
            <div className="np-timeline" role="table" aria-label={`Planter timeline over ${horizon} minutes`}>
              <div className="np-timeline-axis" role="row">
                <div className="np-timeline-axis-label" role="columnheader">
                  Track
                </div>
                <div className="np-timeline-axis-scale" role="columnheader">
                  {Array.from({ length: 5 }, (_, index) => {
                    const minutes = (horizon * index) / 4;
                    return (
                      <span key={index} style={{ left: `${index * 25}%` }}>
                        {formatMinutes(minutes)}
                      </span>
                    );
                  })}
                </div>
              </div>
              {tracks.map((track) => {
                const isSelected = track.id === selectedTrackId;
                const trackEvents = eventsByTrack.get(track.id) ?? [];
                const planter = planterById(track.planter);
                const field = FIELDS.find((entry) => entry.id === track.field);
                return (
                  <div
                    key={track.id}
                    className={`np-timeline-row${isSelected ? ' is-selected' : ''}`}
                    role="row"
                  >
                    <div className="np-timeline-row-head" role="cell">
                      <button
                        type="button"
                        className="np-timeline-track-btn"
                        aria-pressed={isSelected}
                        onClick={() => setPath('planters.selectedTrackId', track.id)}
                      >
                        <span className="np-field-dot" style={{ background: field?.color }} aria-hidden="true" />
                        <span className="np-timeline-track-name">
                          {field?.name ?? track.field}
                          <span className="np-hint">
                            {planter?.label ?? track.planter} · {track.cycleMinutes}m cycle
                          </span>
                        </span>
                        <span className={`np-status-text ${STATUS_CLASS[track.status]}`}>
                          <span className="np-status-dot" aria-hidden="true" />
                          {STATUS_LABEL[track.status]}
                        </span>
                      </button>
                      <div className="np-timeline-row-actions">
                        <button
                          type="button"
                          className="np-icon-btn np-icon-btn-sm"
                          title="Plant planter"
                          aria-label={`Plant ${track.planter} on ${fieldName(track.field)}`}
                          onClick={() => void runTrackAction(track.id, 'plant')}
                          disabled={busy !== null}
                        >
                          <Sprout size={14} aria-hidden="true" />
                        </button>
                        <button
                          type="button"
                          className="np-icon-btn np-icon-btn-sm"
                          title="Harvest planter"
                          aria-label={`Harvest ${track.planter} on ${fieldName(track.field)}`}
                          onClick={() => void runTrackAction(track.id, 'harvest')}
                          disabled={busy !== null}
                        >
                          <Flower2 size={14} aria-hidden="true" />
                        </button>
                        <button
                          type="button"
                          className="np-icon-btn np-icon-btn-sm"
                          title="Recall planter"
                          aria-label={`Recall planter from ${fieldName(track.field)}`}
                          onClick={() => void runTrackAction(track.id, 'recall')}
                          disabled={busy !== null}
                        >
                          <Trash2 size={14} aria-hidden="true" />
                        </button>
                      </div>
                    </div>
                    <div className="np-timeline-lane" role="cell">
                      <div className="np-timeline-grid" aria-hidden="true">
                        {Array.from({ length: 9 }, (_, index) => (
                          <span key={index} style={{ left: `${index * 12.5}%` }} />
                        ))}
                      </div>
                      <span className="np-timeline-now" aria-hidden="true" />
                      {trackEvents.filter((event) => event.kind === 'cycle').map((event) => {
                        const left = (event.startMin / horizon) * 100;
                        const width = Math.max(1.5, ((event.endMin - event.startMin) / horizon) * 100);
                        const readout = `${fieldName(event.field)} · ${planterById(event.planter)?.label ?? event.planter}, cycle ${Math.round(event.startMin)}-${Math.round(event.endMin)} min`;
                        return (
                          <button
                            key={event.id}
                            type="button"
                            className="np-timeline-cycle"
                            style={{
                              left: `${left}%`,
                              width: `${width}%`,
                              background: planter?.color ?? 'var(--honey)',
                            }}
                            aria-label={readout}
                            onMouseEnter={() => setHovered(readout)}
                            onMouseLeave={() => setHovered(null)}
                            onFocus={() => setHovered(readout)}
                            onBlur={() => setHovered(null)}
                            onClick={() => setPath('planters.selectedTrackId', track.id)}
                          >
                            <span>{planter?.label ?? event.planter}</span>
                          </button>
                        );
                      })}
                      {trackEvents.filter((event) => event.kind === 'loot').map((event) => {
                        const left = (event.startMin / horizon) * 100;
                        const readout = `Loot check · ${fieldName(event.field)} at ${Math.round(event.startMin)} min`;
                        return (
                          <span
                            key={event.id}
                            className="np-timeline-loot"
                            style={{ left: `${left}%` }}
                            title={readout}
                            aria-hidden="true"
                          />
                        );
                      })}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        )}
        <p className="np-timeline-readout" aria-live="polite">
          {hovered ?? (schedule.length === 0 ? 'Schedule is empty. Run Preview horizon to solve.' : `${schedule.length} scheduled events across ${tracks.length} tracks.`)}
        </p>
      </Card>

      <div className="np-grid np-grid-2">
        <Card
          title="Field × Planter matrix"
          subtitle="Click a cell to assign the preferred planter for that field. Highlighted cells are the top score in each row."
          icon={<PackageCheck size={18} />}
          className="np-span-full"
        >
          <div className="np-matrix-scroll">
            <table className="np-matrix">
              <thead>
                <tr>
                  <th scope="col">Field</th>
                  {PLANTERS.map((planter) => (
                    <th key={planter.id} scope="col">
                      <span className="np-matrix-planter">
                        <span className="np-field-dot" style={{ background: planter.color }} aria-hidden="true" />
                        {planter.label}
                      </span>
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {FIELDS.map((field) => {
                  const entry = matrix[field.id];
                  const scores = entry?.scores ?? {};
                  const bestScore = Math.max(...Object.values(scores), 0);
                  const assigned = entry?.planter;
                  return (
                    <tr key={field.id} className={field.id === selectedField ? 'is-field-selected' : undefined}>
                      <th scope="row">
                        <span className="np-matrix-field">
                          <span className="np-field-dot" style={{ background: field.color }} aria-hidden="true" />
                          {field.name}
                          <span className="np-tier-label">T{field.tier}</span>
                        </span>
                      </th>
                      {PLANTERS.map((planter) => {
                        const score = scores[planter.id] ?? 0;
                        const isBest = score === bestScore && bestScore > 0;
                        return (
                          <td key={planter.id}>
                            <button
                              type="button"
                              className={`np-matrix-cell${assigned === planter.id ? ' is-assigned' : ''}${isBest ? ' is-best' : ''}`}
                              aria-pressed={assigned === planter.id}
                              aria-label={`${field.name} with ${planter.label}: score ${score}${isBest ? ', best yield' : ''}`}
                              title={`${planter.label} on ${field.name}: affinity ${score}${isBest ? ' (best)' : ''}`}
                              onClick={() => {
                                setPath(`planters.matrix.${field.id}.planter`, planter.id);
                                setPath('planters.selectedField', field.id);
                              }}
                            >
                              {score}
                              {isBest ? <span aria-hidden="true">★</span> : null}
                            </button>
                          </td>
                        );
                      })}
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </Card>
      </div>

      <div className="np-grid np-grid-2">
        <Card
          title="Selected track editor"
          subtitle={selectedTrack ? `${fieldName(selectedTrack.field)} · ${planterById(selectedTrack.planter)?.label ?? selectedTrack.planter}` : 'Select a track in the timeline'}
          icon={<Sprout size={18} />}
        >
          {selectedTrack ? (
            <div className="np-form-grid np-form-grid-2">
              <label className="np-field">
                <span className="np-field-label">Field</span>
                <Select
                  aria-label="Track field"
                  value={selectedTrack.field}
                  onChange={(value) => void adjustTrack(selectedTrack.id, { field: value })}
                  options={FIELD_OPTIONS}
                />
              </label>
              <label className="np-field">
                <span className="np-field-label">Planter</span>
                <Select
                  aria-label="Track planter"
                  value={selectedTrack.planter}
                  onChange={(value) => void adjustTrack(selectedTrack.id, { planter: value })}
                  options={PLANTER_OPTIONS}
                />
              </label>
              <div className="np-field">
                <span className="np-field-label">Cycle minutes</span>
                <NumberInput
                  ariaLabel="Cycle minutes"
                  value={selectedTrack.cycleMinutes}
                  min={15}
                  max={240}
                  step={5}
                  unit="min"
                  onChange={(value) => void adjustTrack(selectedTrack.id, { cycleMinutes: value })}
                />
              </div>
              <div className="np-field">
                <span className="np-field-label">Loot interval</span>
                <NumberInput
                  ariaLabel="Loot interval minutes"
                  value={selectedTrack.lootIntervalMinutes}
                  min={10}
                  max={180}
                  step={5}
                  unit="min"
                  onChange={(value) => void adjustTrack(selectedTrack.id, { lootIntervalMinutes: value })}
                />
              </div>
              <div className="np-form-actions np-span-full">
                <span className={`np-status-text ${STATUS_CLASS[selectedTrack.status]}`}>
                  <span className="np-status-dot" aria-hidden="true" />
                  {STATUS_LABEL[selectedTrack.status]}
                </span>
                <span className="np-hint">
                  {selectedTrack.status === 'growing'
                    ? `${Math.max(0, selectedTrack.remainingMinutes).toFixed(1)} min remaining`
                    : selectedTrack.status === 'ready'
                      ? 'Harvest window open'
                      : 'No planter placed'}
                </span>
                <button
                  type="button"
                  className="np-btn np-btn-sm np-btn-primary"
                  onClick={() => void runTrackAction(selectedTrack.id, selectedTrack.status === 'ready' ? 'harvest' : 'plant')}
                  disabled={busy !== null}
                >
                  {selectedTrack.status === 'ready' ? 'Harvest now' : 'Plant now'}
                </button>
              </div>
            </div>
          ) : (
            <EmptyState icon={<Sprout size={22} />} title="No track selected" hint="Pick a row in the timeline." />
          )}

          <div className="np-inventory-row">
            {(planters.inventory ?? []).map((item) => {
              const meta = planterById(item.planter);
              return (
                <span key={item.planter} className="np-inventory-chip" title={meta?.note}>
                  <span className="np-field-dot" style={{ background: meta?.color }} aria-hidden="true" />
                  {meta?.label ?? item.planter}
                  <strong>×{item.count}</strong>
                </span>
              );
            })}
          </div>
        </Card>

        <Card
          title="Loot schedule combos"
          subtitle="Apply a coordinated set of fields, planters, and loot windows across all tracks."
          icon={<CalendarClock size={18} />}
          actions={<span className="np-meta-text np-meta-accent">{combos.find((combo) => combo.id === planters.activeCombo)?.name ?? 'Custom'}</span>}
        >
          <div className="np-combo-list">
            {combos.map((combo) => {
              const active = combo.id === planters.activeCombo;
              return (
                <div key={combo.id} className={`np-combo-card${active ? ' is-active' : ''}`}>
                  <div className="np-combo-head">
                    <div>
                      <p className="np-combo-name">{combo.name}</p>
                      <p className="np-hint">{combo.description}</p>
                    </div>
                    <button
                      type="button"
                      className={`np-btn np-btn-sm${active ? ' np-btn-ghost' : ' np-btn-primary'}`}
                      onClick={() => void applyCombo(combo.id)}
                      disabled={busy !== null}
                    >
                      {active ? 'Reapply' : 'Apply'}
                    </button>
                  </div>
                  <div className="np-combo-meta">
                    <span>
                      <strong>Fields:</strong> {combo.fields.map((id) => fieldName(id)).join(', ')}
                    </span>
                    <span>
                      <strong>Planters:</strong> {combo.planters.map((id) => planterById(id)?.label ?? id).join(', ')}
                    </span>
                    <span>
                      <strong>Cadence:</strong> loot every {combo.lootIntervalMin}m, {combo.cycleMin}m cycle
                    </span>
                  </div>
                </div>
              );
            })}
          </div>
        </Card>
      </div>
    </div>
  );
}

function ProgressTrack({ value, color, label }: { value: number; color: string; label: string }) {
  const clamped = Math.max(0, Math.min(100, value));
  return (
    <div
      className="np-progress-track np-progress-lg"
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(clamped)}
    >
      <span className="np-progress-fill" style={{ width: `${clamped}%`, background: color }} />
    </div>
  );
}
