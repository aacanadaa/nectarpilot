import { useMemo, useState } from 'react';
import { RotateCcw, Search, SlidersHorizontal, Star } from 'lucide-react';
import { TOKEN_CATEGORIES, TOKEN_CLASSES, type TokenCategory } from '../lib/tokens';
import { PROFILE_KEYS, getBaselineProfile, profilePath, type ProfileKey } from '../lib/profiles';
import { usePathValue } from '../lib/store';
import { useIpc } from '../lib/ipcContext';
import { useToast } from './Toast';
import { Badge } from './Badge';
import { Chip, Select, TextInput } from './controls';

export interface TokenWeightEditorProps {
  profileKey: string;
  compact?: boolean;
}

const CATEGORY_OPTIONS = [
  { value: 'all', label: 'All categories' },
  ...TOKEN_CATEGORIES.map((category) => ({ value: category.id, label: category.label })),
];

export function TokenWeightEditor({ profileKey, compact = false }: TokenWeightEditorProps) {
  const weightsPath = profilePath(profileKey, 'base_token_weights');
  const weights = usePathValue<Record<string, number>>(weightsPath, {});
  const { setPath } = useIpc();
  const { push } = useToast();
  const [query, setQuery] = useState('');
  const [category, setCategory] = useState<'all' | TokenCategory>('all');
  const [highValueOnly, setHighValueOnly] = useState(false);

  const isBuiltIn = (PROFILE_KEYS as readonly string[]).includes(profileKey);
  const baselineWeights = isBuiltIn
    ? getBaselineProfile(profileKey as ProfileKey).base_token_weights
    : undefined;

  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return TOKEN_CLASSES.filter((meta) => {
      if (category !== 'all' && meta.category !== category) return false;
      if (highValueOnly && !meta.highValue && !meta.duped) return false;
      if (!needle) return true;
      return (
        meta.label.toLowerCase().includes(needle) ||
        meta.id.includes(needle) ||
        meta.category.includes(needle)
      );
    });
  }, [query, category, highValueOnly]);

  const tunedCount = useMemo(() => {
    if (!baselineWeights) return 0;
    let count = 0;
    for (const meta of TOKEN_CLASSES) {
      const current = weights?.[meta.id];
      const base = baselineWeights[meta.id];
      if (typeof current === 'number' && Math.abs(current - base) > 0.0001) count += 1;
    }
    return count;
  }, [weights, baselineWeights]);

  const updateWeight = (tokenId: string, value: number) => {
    if (!Number.isFinite(value)) return;
    const clamped = Math.min(5, Math.max(0, Math.round(value * 100) / 100));
    setPath(`${weightsPath}.${tokenId}`, clamped);
  };

  const resetWeights = () => {
    if (!baselineWeights) return;
    setPath(weightsPath, baselineWeights);
    push(`Reset ${profileKey} token weights to baseline.`, 'info');
  };

  return (
    <div className={`np-weight-editor${compact ? ' is-compact' : ''}`}>
      <div className="np-weight-toolbar">
        <div className="np-search-box">
          <Search size={15} aria-hidden="true" className="np-search-icon" />
          <TextInput
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Search 67 token classes…"
            aria-label="Search token classes"
            inputSize="sm"
          />
        </div>
        <Select
          aria-label="Filter by token category"
          value={category}
          onChange={(value) => setCategory(value as 'all' | TokenCategory)}
          options={CATEGORY_OPTIONS}
          className="np-select-sm"
        />
        <Chip
          label="High value"
          active={highValueOnly}
          onClick={() => setHighValueOnly((value) => !value)}
          title="Only show high-value and duped token classes"
        />
        {baselineWeights ? (
          <button
            type="button"
            className="np-btn np-btn-sm np-btn-ghost"
            onClick={resetWeights}
            disabled={tunedCount === 0}
            title="Restore this profile's built-in baseline weights"
          >
            <RotateCcw size={13} aria-hidden="true" />
            Reset
          </button>
        ) : null}
      </div>

      <div className="np-weight-meta">
        <span>
          Showing {filtered.length} of {TOKEN_CLASSES.length} classes
        </span>
        <span className="np-weight-meta-sep" aria-hidden="true">
          ·
        </span>
        <span>
          <SlidersHorizontal size={12} aria-hidden="true" /> {tunedCount} tuned from baseline
        </span>
      </div>

      <div className="np-weight-list" role="list" aria-label={`${profileKey} token weights`}>
        {filtered.length === 0 ? (
          <p className="np-weight-empty">No token classes match “{query}”.</p>
        ) : (
          filtered.map((meta) => {
            const current = typeof weights?.[meta.id] === 'number' ? weights[meta.id] : 1;
            const base = baselineWeights?.[meta.id];
            const tuned = typeof base === 'number' && Math.abs(current - base) > 0.0001;
            return (
              <div className="np-weight-row" role="listitem" key={meta.id} data-token={meta.id}>
                <div className="np-weight-info">
                  <div className="np-weight-name-line">
                    <span className="np-weight-label">{meta.label}</span>
                    {meta.highValue ? (
                      <Star size={12} className="np-weight-star" aria-label="High value" />
                    ) : null}
                    {meta.duped ? <Badge tone="violet">Duped</Badge> : null}
                    <Badge tone="neutral">{meta.category.replace('_', ' ')}</Badge>
                    <span className="np-weight-lifespan">{meta.defaultLifespan}s</span>
                  </div>
                  <code className="np-weight-id">{meta.id}</code>
                </div>
                <div className="np-weight-control">
                  <input
                    type="range"
                    className="np-slider np-weight-slider"
                    min={0}
                    max={5}
                    step={0.05}
                    value={current}
                    aria-label={`${meta.label} weight`}
                    aria-valuetext={`${current.toFixed(2)}×`}
                    onChange={(event) => updateWeight(meta.id, Number(event.target.value))}
                  />
                  <input
                    type="number"
                    className={`np-input np-input-sm np-weight-number${tuned ? ' is-tuned' : ''}`}
                    min={0}
                    max={5}
                    step={0.05}
                    value={current}
                    aria-label={`${meta.label} numeric weight`}
                    onChange={(event) => {
                      const parsed = Number(event.target.value);
                      if (Number.isFinite(parsed)) updateWeight(meta.id, parsed);
                    }}
                  />
                  <span className="np-weight-suffix">×</span>
                </div>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}
