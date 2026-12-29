import { useState, type FormEvent } from 'react';
import {
  ArrowDown,
  ArrowUp,
  Bug,
  Crown,
  Gift,
  ListOrdered,
  Puzzle,
  ScrollText,
  Sparkles,
  X,
} from 'lucide-react';
import { Card } from '../../components/Card';
import { Badge } from '../../components/Badge';
import { Toggle } from '../../components/Toggle';
import { Slider } from '../../components/Slider';
import { Chip, Field, Kbd, Segmented, TextInput } from '../../components/controls';
import { usePathValue } from '../../lib/store';
import { useIpc } from '../../lib/ipcContext';
import { FIELDS, fieldName } from '../../lib/planters';

interface BugConfig {
  enabled?: boolean;
  fields?: Record<string, boolean>;
}

interface BearConfig {
  enabled?: boolean;
  skips?: string[];
}

interface CollectState {
  dispensers?: {
    fruits?: boolean;
    passes?: boolean;
    beesmas?: boolean;
    fruitsFields?: string[];
    cadenceSec?: number;
  };
  bugs?: Record<string, BugConfig>;
  bugsLootGroups?: Record<string, boolean>;
  quests?: {
    autoTurnIn?: boolean;
    maxActive?: number;
    bears?: Record<string, BearConfig>;
  };
  buffs?: {
    stickerStack?: { enabled?: boolean; targetStack?: number; minStack?: number };
    hqBoosters?: { enabled?: boolean; blue?: boolean; red?: boolean; white?: boolean; minMinutes?: number };
    windShrine?: { enabled?: boolean; minStacks?: number; autoOffer?: boolean };
  };
  bosses?: Record<string, { enabled?: boolean; autoJoin?: boolean; minDelaySec?: number }>;
  memoryMatch?: {
    enabled?: boolean;
    mode?: string;
    autoPlay?: boolean;
    maxAttempts?: number;
    lootPriority?: string[];
  };
}

interface QuestRow {
  id: string;
  name: string;
  progress: number;
  total: number;
  active: boolean;
  skipped?: boolean;
}

const BUG_META: { id: string; name: string; note: string }[] = [
  { id: 'ladybug', name: 'Ladybug', note: 'Clover / strawberry / pineapple' },
  { id: 'rhino_beetle', name: 'Rhino Beetle', note: 'Cactus / rose / pine tree' },
  { id: 'ant', name: 'Ant', note: 'Sunflower / dandelion / mushroom' },
  { id: 'fire_ant', name: 'Fire Ant', note: 'Pepper / cactus / pineapple' },
  { id: 'spider', name: 'Spider', note: 'Spider / bamboo' },
  { id: 'mantis', name: 'Mantis', note: 'Blue flower / clover' },
];

const LOOT_GROUPS: { id: string; label: string }[] = [
  { id: 'eggs', label: 'Eggs' },
  { id: 'tickets', label: 'Tickets' },
  { id: 'treats', label: 'Treats' },
  { id: 'royalJelly', label: 'Royal Jelly' },
  { id: 'glitter', label: 'Glitter' },
  { id: 'starJelly', label: 'Star Jelly' },
];

const BEAR_META: { id: string; name: string; note: string }[] = [
  { id: 'black_bear', name: 'Black Bear', note: 'Intro questline' },
  { id: 'brown_bear', name: 'Brown Bear', note: 'Mid-game questline' },
  { id: 'polar_bear', name: 'Polar Bear', note: 'Winter quests' },
  { id: 'riley_bee', name: 'Riley Bee', note: 'Red bee quests' },
  { id: 'bucko_bee', name: 'Bucko Bee', note: 'Blue bee quests' },
  { id: 'onett', name: 'Onett', note: 'Event quests' },
  { id: 'spirit_bear', name: 'Spirit Bear', note: 'Late-game quests' },
  { id: 'gummy_bear', name: 'Gummy Bear', note: 'Seasonal quests' },
];

const FRUIT_FIELD_OPTIONS = ['sunflower', 'strawberry', 'pineapple', 'blue_flower', 'clover', 'cactus'];

const BOSS_META: { id: string; name: string; note: string }[] = [
  { id: 'stump_snail', name: 'Stump Snail', note: 'Slow spawn timer; join when ready' },
  { id: 'king_beetle', name: 'King Beetle', note: 'Requires a tuned field route' },
  { id: 'coconut_crab', name: 'Coconut Crab', note: 'Coconut field event boss' },
];

const MEMORY_MODES = [
  { value: 'basic', label: 'Basic' },
  { value: 'extreme', label: 'Extreme' },
  { value: 'winter', label: 'Winter' },
  { value: 'mega', label: 'Mega' },
];

export function CollectTab() {
  const { setPath } = useIpc();
  const collect = usePathValue<CollectState>('settings.collect', {});
  const questRows = usePathValue<QuestRow[]>('state.dashboard.quests', []);

  const dispensers = collect.dispensers ?? {};
  const bugs = collect.bugs ?? {};
  const lootGroups = collect.bugsLootGroups ?? {};
  const quests = collect.quests ?? {};
  const buffs = collect.buffs ?? {};
  const bosses = collect.bosses ?? {};
  const memory = collect.memoryMatch ?? {};
  const fruitFields = dispensers.fruitsFields ?? [];
  const lootPriority = memory.lootPriority ?? [];

  const enabledBugs = BUG_META.filter((bug) => bugs[bug.id]?.enabled).length;
  const enabledBears = BEAR_META.filter((bear) => quests.bears?.[bear.id]?.enabled).length;

  const toggleFruitField = (fieldId: string) => {
    const next = fruitFields.includes(fieldId)
      ? fruitFields.filter((entry) => entry !== fieldId)
      : [...fruitFields, fieldId];
    setPath('settings.collect.dispensers.fruitsFields', next);
  };

  const movePriority = (index: number, direction: -1 | 1) => {
    const target = index + direction;
    if (target < 0 || target >= lootPriority.length) return;
    const next = lootPriority.slice();
    const [item] = next.splice(index, 1);
    next.splice(target, 0, item);
    setPath('settings.collect.memoryMatch.lootPriority', next);
  };

  return (
    <div className="np-tab-content">
      <div className="np-grid np-grid-2">
        <Card
          title="Dispensers"
          subtitle="Collect free dispenser items when their cooldown expires."
          icon={<Gift size={18} />}
          actions={<Badge tone={dispensers.fruits || dispensers.passes || dispensers.beesmas ? 'honey' : 'neutral'}>
            {[dispensers.fruits, dispensers.passes, dispensers.beesmas].filter(Boolean).length} of 3 on
          </Badge>}
        >
          <div className="np-toggle-stack">
            <Toggle
              label="Fruits dispenser"
              description="Pick up field fruits in the selected fields"
              checked={Boolean(dispensers.fruits)}
              onChange={(checked) => setPath('settings.collect.dispensers.fruits', checked)}
            />
            <Toggle
              label="Passes dispenser"
              description="Claim daily passes and event passes"
              checked={Boolean(dispensers.passes)}
              onChange={(checked) => setPath('settings.collect.dispensers.passes', checked)}
            />
            <Toggle
              label="Beesmas dispenser"
              description="Seasonal gifts and event drops"
              checked={Boolean(dispensers.beesmas)}
              onChange={(checked) => setPath('settings.collect.dispensers.beesmas', checked)}
            />
          </div>
          <div className="np-field-block">
            <p className="np-kicker">Fruit field selection</p>
            <div className="np-chip-row" role="group" aria-label="Fruit dispenser fields">
              {FRUIT_FIELD_OPTIONS.map((fieldId) => (
                <Chip
                  key={fieldId}
                  label={fieldName(fieldId)}
                  color={FIELDS.find((field) => field.id === fieldId)?.color}
                  active={fruitFields.includes(fieldId)}
                  onClick={() => toggleFruitField(fieldId)}
                />
              ))}
            </div>
          </div>
          <Slider
            label="Dispenser cadence"
            value={dispensers.cadenceSec ?? 30}
            min={10}
            max={120}
            step={5}
            unit="s"
            onChange={(value) => setPath('settings.collect.dispensers.cadenceSec', value)}
          />
        </Card>

        <Card
          title="Memory Match"
          subtitle="Auto-play Memory Match with configurable loot priority."
          icon={<Puzzle size={18} />}
          actions={<Badge tone={memory.enabled ? 'honey' : 'neutral'}>{memory.mode ?? 'basic'}</Badge>}
        >
          <Toggle
            label="Enable Memory Match"
            description="Play memory match minigames when detected"
            checked={Boolean(memory.enabled)}
            onChange={(checked) => setPath('settings.collect.memoryMatch.enabled', checked)}
          />
          <div className="np-field-block">
            <p className="np-kicker">Mode</p>
            <Segmented
              ariaLabel="Memory Match mode"
              options={MEMORY_MODES}
              value={memory.mode ?? 'basic'}
              onChange={(value) => setPath('settings.collect.memoryMatch.mode', value)}
            />
          </div>
          <div className="np-form-grid np-form-grid-2">
            <Toggle
              label="Auto play"
              checked={memory.autoPlay !== false}
              onChange={(checked) => setPath('settings.collect.memoryMatch.autoPlay', checked)}
            />
            <Slider
              label="Max attempts per board"
              value={memory.maxAttempts ?? 3}
              min={1}
              max={10}
              step={1}
              onChange={(value) => setPath('settings.collect.memoryMatch.maxAttempts', value)}
            />
          </div>
          <div className="np-field-block">
            <p className="np-kicker">
              <ListOrdered size={13} aria-hidden="true" /> Loot priority
            </p>
            <ol className="np-priority-list">
              {lootPriority.map((item, index) => (
                <li key={`${item}-${index}`} className="np-priority-item">
                  <span className="np-priority-index">{index + 1}</span>
                  <span className="np-priority-label">{item}</span>
                  <span className="np-priority-actions">
                    <button
                      type="button"
                      className="np-icon-btn np-icon-btn-sm"
                      aria-label={`Move ${item} up`}
                      disabled={index === 0}
                      onClick={() => movePriority(index, -1)}
                    >
                      <ArrowUp size={13} aria-hidden="true" />
                    </button>
                    <button
                      type="button"
                      className="np-icon-btn np-icon-btn-sm"
                      aria-label={`Move ${item} down`}
                      disabled={index === lootPriority.length - 1}
                      onClick={() => movePriority(index, 1)}
                    >
                      <ArrowDown size={13} aria-hidden="true" />
                    </button>
                  </span>
                </li>
              ))}
            </ol>
          </div>
        </Card>

        <Card
          title="Bug Run"
          subtitle="Hunt the six field bugs and choose which loot groups to collect."
          icon={<Bug size={18} />}
          className="np-span-full"
          actions={<Badge tone={enabledBugs > 0 ? 'honey' : 'neutral'}>{enabledBugs} of 6 bugs</Badge>}
        >
          <div className="np-field-block">
            <p className="np-kicker">Enabled loot groups</p>
            <div className="np-chip-row" role="group" aria-label="Bug loot groups">
              {LOOT_GROUPS.map((group) => (
                <Chip
                  key={group.id}
                  label={group.label}
                  active={Boolean(lootGroups[group.id])}
                  onClick={() => setPath(`settings.collect.bugsLootGroups.${group.id}`, !lootGroups[group.id])}
                />
              ))}
            </div>
          </div>
          <div className="np-bug-grid">
            {BUG_META.map((bug) => {
              const config = bugs[bug.id] ?? {};
              const fieldToggles = config.fields ?? {};
              return (
                <div key={bug.id} className={`np-bug-card${config.enabled ? ' is-enabled' : ''}`}>
                  <Toggle
                    label={bug.name}
                    description={bug.note}
                    checked={Boolean(config.enabled)}
                    onChange={(checked) => setPath(`settings.collect.bugs.${bug.id}.enabled`, checked)}
                  />
                  <div className="np-chip-row np-chip-row-sm">
                    {Object.keys(fieldToggles).map((fieldId) => (
                      <Chip
                        key={fieldId}
                        label={fieldName(fieldId)}
                        color={FIELDS.find((field) => field.id === fieldId)?.color}
                        active={Boolean(fieldToggles[fieldId])}
                        onClick={() =>
                          setPath(
                            `settings.collect.bugs.${bug.id}.fields.${fieldId}`,
                            !fieldToggles[fieldId],
                          )
                        }
                      />
                    ))}
                  </div>
                </div>
              );
            })}
          </div>
        </Card>

        <Card
          title="Quests"
          subtitle="Auto turn-in and skip lists for the eight quest bears."
          icon={<ScrollText size={18} />}
          className="np-span-full"
          actions={<Badge tone={quests.autoTurnIn !== false ? 'honey' : 'neutral'}>{enabledBears} of 8 enabled</Badge>}
        >
          <div className="np-form-grid np-form-grid-2 np-quest-globals">
            <Toggle
              label="Auto turn in quests"
              description="Turn in completed quests automatically"
              checked={quests.autoTurnIn !== false}
              onChange={(checked) => setPath('settings.collect.quests.autoTurnIn', checked)}
            />
            <Slider
              label="Max active quests"
              value={quests.maxActive ?? 3}
              min={1}
              max={5}
              step={1}
              onChange={(value) => setPath('settings.collect.quests.maxActive', value)}
            />
          </div>
          <div className="np-quest-grid">
            {BEAR_META.map((bear) => {
              const config = quests.bears?.[bear.id] ?? {};
              const row = questRows.find((entry) => entry.id === bear.id);
              return (
                <div key={bear.id} className={`np-quest-card${config.enabled ? ' is-enabled' : ''}`}>
                  <div className="np-quest-head">
                    <Toggle
                      label={bear.name}
                      description={bear.note}
                      checked={Boolean(config.enabled)}
                      onChange={(checked) => setPath(`settings.collect.quests.bears.${bear.id}.enabled`, checked)}
                    />
                    {row ? (
                      <Badge tone={row.active ? 'ok' : row.skipped ? 'warn' : 'neutral'}>
                        {row.skipped ? 'Skipped' : `${row.progress}/${row.total}`}
                      </Badge>
                    ) : null}
                  </div>
                  <SkipListEditor bearId={bear.id} skips={config.skips ?? []} />
                </div>
              );
            })}
          </div>
        </Card>

        <Card
          title="Buffs"
          subtitle="Sticker Stack, HQ Boosters, and Wind Shrine automation."
          icon={<Sparkles size={18} />}
        >
          <div className="np-subcard">
            <div className="np-subcard-head">
              <h3>Sticker Stack</h3>
              <Toggle
                hideLabel
                ariaLabel="Enable Sticker Stack"
                checked={Boolean(buffs.stickerStack?.enabled)}
                onChange={(checked) => setPath('settings.collect.buffs.stickerStack.enabled', checked)}
              />
            </div>
            <Slider
              label="Target stack size"
              value={buffs.stickerStack?.targetStack ?? 50}
              min={10}
              max={100}
              step={5}
              onChange={(value) => setPath('settings.collect.buffs.stickerStack.targetStack', value)}
            />
            <Slider
              label="Minimum stack"
              value={buffs.stickerStack?.minStack ?? 20}
              min={0}
              max={50}
              step={5}
              onChange={(value) => setPath('settings.collect.buffs.stickerStack.minStack', value)}
            />
          </div>

          <div className="np-subcard">
            <div className="np-subcard-head">
              <h3>HQ Boosters</h3>
              <Toggle
                hideLabel
                ariaLabel="Enable HQ Boosters"
                checked={Boolean(buffs.hqBoosters?.enabled)}
                onChange={(checked) => setPath('settings.collect.buffs.hqBoosters.enabled', checked)}
              />
            </div>
            <div className="np-chip-row">
              {(['blue', 'red', 'white'] as const).map((color) => (
                <Chip
                  key={color}
                  label={`${color[0].toUpperCase()}${color.slice(1)} booster`}
                  active={Boolean(buffs.hqBoosters?.[color])}
                  onClick={() => setPath(`settings.collect.buffs.hqBoosters.${color}`, !buffs.hqBoosters?.[color])}
                />
              ))}
            </div>
            <Slider
              label="Minimum remaining time"
              value={buffs.hqBoosters?.minMinutes ?? 5}
              min={1}
              max={30}
              unit="min"
              onChange={(value) => setPath('settings.collect.buffs.hqBoosters.minMinutes', value)}
            />
          </div>

          <div className="np-subcard">
            <div className="np-subcard-head">
              <h3>Wind Shrine</h3>
              <Toggle
                hideLabel
                ariaLabel="Enable Wind Shrine"
                checked={Boolean(buffs.windShrine?.enabled)}
                onChange={(checked) => setPath('settings.collect.buffs.windShrine.enabled', checked)}
              />
            </div>
            <Slider
              label="Minimum stacks"
              value={buffs.windShrine?.minStacks ?? 3}
              min={1}
              max={10}
              onChange={(value) => setPath('settings.collect.buffs.windShrine.minStacks', value)}
            />
            <Toggle
              label="Auto offer"
              description="Offer when the shrine is ready"
              checked={Boolean(buffs.windShrine?.autoOffer)}
              onChange={(checked) => setPath('settings.collect.buffs.windShrine.autoOffer', checked)}
            />
          </div>
        </Card>

        <Card
          title="Bosses"
          subtitle="Join boss fights when your party is ready."
          icon={<Crown size={18} />}
        >
          <div className="np-boss-list">
            {BOSS_META.map((boss) => {
              const config = bosses[boss.id] ?? {};
              return (
                <div key={boss.id} className={`np-boss-card${config.enabled ? ' is-enabled' : ''}`}>
                  <Toggle
                    label={boss.name}
                    description={boss.note}
                    checked={Boolean(config.enabled)}
                    onChange={(checked) => setPath(`settings.collect.bosses.${boss.id}.enabled`, checked)}
                  />
                  <div className="np-form-grid np-form-grid-2">
                    <Toggle
                      label="Auto join"
                      checked={config.autoJoin !== false}
                      onChange={(checked) => setPath(`settings.collect.bosses.${boss.id}.autoJoin`, checked)}
                    />
                    <Slider
                      label="Min delay"
                      value={config.minDelaySec ?? 60}
                      min={10}
                      max={180}
                      step={5}
                      unit="s"
                      compact
                      onChange={(value) => setPath(`settings.collect.bosses.${boss.id}.minDelaySec`, value)}
                    />
                  </div>
                </div>
              );
            })}
          </div>
          <p className="np-hint np-note-row">
            <Kbd>Dry-run</Kbd> boss actions are logged without sending input until live input is unlocked.
          </p>
        </Card>
      </div>
    </div>
  );
}

function SkipListEditor({ bearId, skips }: { bearId: string; skips: string[] }) {
  const { setPath } = useIpc();
  const [draft, setDraft] = useState('');

  const addSkip = (event: FormEvent) => {
    event.preventDefault();
    const term = draft.trim();
    if (!term) return;
    if (skips.some((entry) => entry.toLowerCase() === term.toLowerCase())) {
      setDraft('');
      return;
    }
    setPath(`settings.collect.quests.bears.${bearId}.skips`, [...skips, term]);
    setDraft('');
  };

  const removeSkip = (index: number) => {
    setPath(
      `settings.collect.quests.bears.${bearId}.skips`,
      skips.filter((_, i) => i !== index),
    );
  };

  return (
    <div className="np-skip-editor">
      <div className="np-skip-list" aria-label={`Skip list for ${bearId}`}>
        {skips.length === 0 ? (
          <span className="np-hint">No skipped quests.</span>
        ) : (
          skips.map((term, index) => (
            <span key={`${term}-${index}`} className="np-skip-tag">
              {term}
              <button
                type="button"
                className="np-skip-remove"
                aria-label={`Remove skip ${term}`}
                onClick={() => removeSkip(index)}
              >
                <X size={11} aria-hidden="true" />
              </button>
            </span>
          ))
        )}
      </div>
      <form className="np-skip-form" onSubmit={addSkip}>
        <Field label={`Add skip term for ${bearId}`} className="np-sr-only">
          <TextInput
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
            placeholder="Skip quest name…"
            inputSize="sm"
            aria-label={`Add skip term for ${bearId}`}
          />
        </Field>
        <button type="submit" className="np-btn np-btn-sm" disabled={!draft.trim()}>
          Add skip
        </button>
      </form>
    </div>
  );
}
