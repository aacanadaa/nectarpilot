import { useMemo, useState } from 'react';
import {
  Activity,
  BarChart3,
  Clock,
  Copy,
  Eye,
  EyeOff,
  FileText,
  Filter,
  FlaskConical,
  Hexagon,
  Hourglass,
  ListChecks,
  MessageSquare,
  Search,
  Send,
  Sprout,
} from 'lucide-react';
import { Card } from '../../components/Card';
import { Badge } from '../../components/Badge';
import { Toggle } from '../../components/Toggle';
import { LineChart, type LineSeries } from '../../components/LineChart';
import { BarChart } from '../../components/BarChart';
import { StatTile, Field, Select, TextInput, Chip } from '../../components/controls';
import { usePathValue } from '../../lib/store';
import { useIpc } from '../../lib/ipcContext';
import { useToast } from '../../components/Toast';
import { redactText } from '../../lib/redact';
import { NECTAR_TYPES, fieldName } from '../../lib/planters';
import { formatClock, formatCompact, formatDuration, formatNumber } from '../../lib/format';

interface LogEntry {
  id?: string;
  ts: string;
  level: string;
  source?: string;
  message: string;
}

interface SessionStats {
  honey?: number;
  honeyPerHour?: number;
  sessionBestHoneyPerHour?: number;
  activeTimeSec?: number;
  nectarCollected?: number;
  tokensCollected?: number;
  tokensPerMin?: number;
  planterHarvests?: number;
  questsCompleted?: number;
  bugsDefeated?: number;
  uptimePct?: number;
}

interface HourlyPoint {
  label: string;
  honey?: number;
  honeyPerHour?: number;
}

interface NectarSeriesPoint {
  label: string;
  comforting?: number;
  motivating?: number;
  refreshing?: number;
  satisfying?: number;
  invigorating?: number;
}

interface StatisticsState {
  session?: SessionStats;
  hourly?: HourlyPoint[];
  history?: { date: string; honey: number; hours: number }[];
}

interface AnalyticsState {
  nectarSeries?: NectarSeriesPoint[];
  tokenCounts?: { label: string; value: number; color?: string }[];
  fieldTime?: { field: string; minutes: number }[];
}

interface DiscordSettings {
  enabled?: boolean;
  webhookUrl?: string;
  hourlyReport?: boolean;
  reportTheme?: string;
  botPrefix?: string;
  richPresence?: boolean;
}

type LevelFilter = 'all' | 'info' | 'warn' | 'error' | 'debug';

const REPORT_THEMES = [
  { value: 'midnight', label: 'Midnight' },
  { value: 'amber', label: 'Amber Honey' },
  { value: 'light', label: 'Light' },
  { value: 'compact', label: 'Compact' },
];

const LEVEL_FILTERS: { id: LevelFilter; label: string }[] = [
  { id: 'all', label: 'All' },
  { id: 'info', label: 'Info' },
  { id: 'warn', label: 'Warn' },
  { id: 'error', label: 'Error' },
  { id: 'debug', label: 'Debug' },
];

export function StatusTab() {
  const { rpc, setPath } = useIpc();
  const { push } = useToast();
  const statistics = usePathValue<StatisticsState>('statistics', {});
  const analytics = usePathValue<AnalyticsState>('analytics', {});
  const logs = usePathValue<LogEntry[]>('state.logs', []);
  const discord = usePathValue<DiscordSettings>('settings.discord', {});

  const [levelFilter, setLevelFilter] = useState<LevelFilter>('all');
  const [logQuery, setLogQuery] = useState('');
  const [showWebhook, setShowWebhook] = useState(false);
  const [preview, setPreview] = useState<string | null>(null);
  const [previewing, setPreviewing] = useState(false);

  const session = statistics.session ?? {};
  const hourly = statistics.hourly ?? [];
  const nectarSeries = analytics.nectarSeries ?? [];
  const tokenCounts = analytics.tokenCounts ?? [];
  const fieldTime = analytics.fieldTime ?? [];

  const filteredLogs = useMemo(() => {
    const needle = logQuery.trim().toLowerCase();
    const list = Array.isArray(logs) ? logs : [];
    return list
      .filter((entry) => {
        if (levelFilter !== 'all') {
          const level = (entry.level ?? 'info').toLowerCase();
          if (levelFilter === 'info' && !(level === 'info' || level === 'success')) return false;
          if (levelFilter !== 'info' && level !== levelFilter) return false;
        }
        if (!needle) return true;
        return (
          (entry.message ?? '').toLowerCase().includes(needle) ||
          (entry.source ?? '').toLowerCase().includes(needle) ||
          (entry.level ?? '').toLowerCase().includes(needle)
        );
      })
      .slice()
      .reverse();
  }, [logs, levelFilter, logQuery]);

  const honeySeries: LineSeries[] = [
    {
      name: 'Honey / hr',
      color: 'var(--honey)',
      values: hourly.map((point) => Number(point.honeyPerHour ?? point.honey ?? 0)),
    },
  ];

  const nectarLines: LineSeries[] = NECTAR_TYPES.map((nectar) => ({
    name: nectar.label,
    color: nectar.color,
    values: nectarSeries.map((point) => Number(point[nectar.id] ?? 0)),
  }));

  const webhookConfigured = Boolean((discord.webhookUrl ?? '').trim());

  const buildLocalPreview = (): string => {
    const lines = [
      '**NectarPilot Session Report (preview)**',
      `- Honey: ${formatNumber(session.honey ?? 0)} (best ${formatCompact(session.sessionBestHoneyPerHour ?? 0)}/hr)`,
      `- Honey/hr: ${formatNumber(session.honeyPerHour ?? 0)}`,
      `- Active time: ${formatDuration(session.activeTimeSec ?? 0)} · uptime ${session.uptimePct ?? 0}%`,
      `- Nectar collected: ${session.nectarCollected ?? 0} · tokens: ${formatNumber(session.tokensCollected ?? 0)}`,
      `- Planter harvests: ${session.planterHarvests ?? 0} · quests: ${session.questsCompleted ?? 0}`,
      `- Discord webhook: ${webhookConfigured ? '[REDACTED]' : 'not configured (disabled)'}`,
      `- Delivery: ${discord.enabled ? `enabled · hourly ${discord.hourlyReport !== false ? 'on' : 'off'} · theme ${discord.reportTheme ?? 'midnight'}` : 'disabled (opt-in)'}`,
      '',
      '_Nothing was sent. Secrets are redacted._',
    ];
    return redactText(lines.join('\n'));
  };

  const generatePreview = async () => {
    setPreviewing(true);
    try {
      const result = await rpc<{ markdown?: string }>('Control', 'TriggerReportPreview');
      const markdown = typeof result?.markdown === 'string' ? result.markdown : buildLocalPreview();
      setPreview(redactText(markdown));
      push('Sanitized report preview generated — nothing was sent.', 'success');
    } catch (error) {
      setPreview(buildLocalPreview());
      push(error instanceof Error ? error.message : 'Could not generate preview', 'error');
    } finally {
      setPreviewing(false);
    }
  };

  const copyText = async (text: string, label: string) => {
    try {
      await navigator.clipboard?.writeText(text);
      push(`${label} copied to clipboard.`, 'success');
    } catch {
      push('Clipboard unavailable in this context.', 'warn');
    }
  };

  const copyLogs = () => {
    const text = filteredLogs
      .slice()
      .reverse()
      .map((entry) => `[${formatClock(entry.ts)}] [${(entry.level ?? 'info').toUpperCase()}] [${entry.source ?? 'engine'}] ${entry.message}`)
      .join('\n');
    void copyText(text, `${filteredLogs.length} log lines`);
  };

  return (
    <div className="np-tab-content">
      <div className="np-stat-grid np-stat-grid-4">
        <StatTile
          label="Honey / hour"
          value={formatCompact(session.honeyPerHour ?? 0)}
          hint={`Best ${formatCompact(session.sessionBestHoneyPerHour ?? 0)}/hr this session`}
          icon={<Hexagon size={16} />}
          tone="honey"
        />
        <StatTile
          label="Total honey"
          value={formatNumber(session.honey ?? 0)}
          hint={`Tokens ${formatNumber(session.tokensCollected ?? 0)} · ${session.tokensPerMin ?? 0}/min`}
          icon={<BarChart3 size={16} />}
        />
        <StatTile
          label="Active time"
          value={formatDuration(session.activeTimeSec ?? 0)}
          hint={`Uptime ${session.uptimePct ?? 0}%`}
          icon={<Clock size={16} />}
          tone="blue"
        />
        <StatTile
          label="Nectar collected"
          value={formatNumber(session.nectarCollected ?? 0)}
          hint={`${session.planterHarvests ?? 0} planter harvests`}
          icon={<Sprout size={16} />}
          tone="ok"
        />
        <StatTile label="Tokens / min" value={(session.tokensPerMin ?? 0).toFixed(1)} hint="Smoothing window 60s" icon={<Activity size={16} />} />
        <StatTile label="Planter harvests" value={formatNumber(session.planterHarvests ?? 0)} hint="Session total" icon={<Sprout size={16} />} />
        <StatTile label="Quests completed" value={formatNumber(session.questsCompleted ?? 0)} hint="Auto turn-in honoured" icon={<ListChecks size={16} />} />
        <StatTile label="Bugs defeated" value={formatNumber(session.bugsDefeated ?? 0)} hint="Bug run session total" icon={<FlaskConical size={16} />} />
      </div>

      <div className="np-grid np-grid-2">
        <Card title="Honey rate" subtitle="Hourly honey per hour across the session." icon={<BarChart3 size={18} />}>
          {hourly.length > 0 ? (
            <LineChart
              ariaLabel="Honey per hour by hour"
              labels={hourly.map((point) => point.label)}
              series={honeySeries}
              formatValue={(value) => `${formatCompact(value)}/hr`}
            />
          ) : (
            <p className="np-hint">No hourly statistics available yet.</p>
          )}
        </Card>

        <Card title="Nectar trajectory" subtitle="Five nectar types over the last 55 minutes." icon={<Sprout size={18} />}>
          {nectarSeries.length > 0 ? (
            <LineChart
              ariaLabel="Nectar levels by nectar type"
              labels={nectarSeries.map((point) => point.label)}
              series={nectarLines}
              formatValue={(value) => `${Math.round(value)}%`}
              yMin={0}
              yMax={100}
              height={240}
            />
          ) : (
            <p className="np-hint">No nectar telemetry available yet.</p>
          )}
        </Card>

        <Card title="Tokens by class category" subtitle="Session token pickups grouped by taxonomy." icon={<Filter size={18} />}>
          <BarChart
            ariaLabel="Tokens collected by class category"
            data={tokenCounts.map((entry) => ({ label: entry.label, value: entry.value, color: entry.color }))}
            formatValue={(value) => formatNumber(value)}
          />
        </Card>

        <Card title="Field time" subtitle="Minutes spent per field this session." icon={<Hourglass size={18} />}>
          <BarChart
            layout="horizontal"
            ariaLabel="Minutes spent per field"
            data={fieldTime.map((entry) => ({ label: fieldName(entry.field), value: entry.minutes }))}
            formatValue={(value) => `${value}m`}
          />
        </Card>
      </div>

      <Card
        title="Live log stream"
        subtitle="Filterable engine log tail (newest first)."
        icon={<FileText size={18} />}
        actions={
          <div className="np-inline-actions">
            <Badge tone="neutral">
              {filteredLogs.length} of {Array.isArray(logs) ? logs.length : 0} lines
            </Badge>
            <button type="button" className="np-btn np-btn-sm" onClick={copyLogs}>
              <Copy size={13} aria-hidden="true" />
              Copy logs
            </button>
          </div>
        }
      >
        <div className="np-log-toolbar">
          <div className="np-log-filters" role="group" aria-label="Filter log level">
            {LEVEL_FILTERS.map((filter) => (
              <Chip
                key={filter.id}
                label={filter.label}
                active={levelFilter === filter.id}
                onClick={() => setLevelFilter(filter.id)}
              />
            ))}
          </div>
          <div className="np-search-box">
            <Search size={15} aria-hidden="true" className="np-search-icon" />
            <TextInput
              type="search"
              value={logQuery}
              onChange={(event) => setLogQuery(event.target.value)}
              placeholder="Filter by message, source, or level…"
              aria-label="Search log messages"
              inputSize="sm"
            />
          </div>
        </div>
        <div className="np-log-stream" role="log" aria-live="polite" aria-label="Engine log entries" tabIndex={0}>
          {filteredLogs.length === 0 ? (
            <p className="np-log-empty">No log entries match the current filter.</p>
          ) : (
            filteredLogs.map((entry, index) => {
              const level = (entry.level ?? 'info').toLowerCase();
              return (
                <div key={entry.id ?? `${entry.ts}-${index}`} className={`np-log-line np-log-${level}`}>
                  <span className="np-log-time">{formatClock(entry.ts)}</span>
                  <span className={`np-log-level np-log-level-${level}`}>{(level || 'info').toUpperCase()}</span>
                  <span className="np-log-source">{entry.source ?? 'engine'}</span>
                  <span className="np-log-message">{entry.message}</span>
                </div>
              );
            })
          )}
        </div>
      </Card>

      <Card
        title="Discord webhook reports"
        subtitle="Opt-in hourly reports. Disabled by default; secrets are always redacted from exports and previews."
        icon={<MessageSquare size={18} />}
        actions={
          <Badge tone={discord.enabled ? 'honey' : 'neutral'} dot>
            {discord.enabled ? 'Enabled (opt-in)' : 'Disabled'}
          </Badge>
        }
      >
        <div className="np-grid np-grid-2 np-webhook-grid">
          <div className="np-form-stack">
            <Toggle
              label="Enable Discord webhook reports"
              description="Off by default. Turning this on only reports when a URL is configured."
              checked={Boolean(discord.enabled)}
              onChange={(checked) => setPath('settings.discord.enabled', checked)}
            />
            <Field
              label="Webhook URL (secret)"
              hint="Stored locally in settings; shown as [REDACTED] in previews, exports, and diagnostics."
            >
              <div className="np-inline-input">
                <TextInput
                  type={showWebhook ? 'text' : 'password'}
                  value={discord.webhookUrl ?? ''}
                  onChange={(event) => setPath('settings.discord.webhookUrl', event.target.value)}
                  placeholder="Paste webhook URL (stored locally)"
                  aria-label="Discord webhook URL"
                  autoComplete="off"
                  spellCheck={false}
                />
                <button
                  type="button"
                  className="np-icon-btn"
                  aria-label={showWebhook ? 'Hide webhook URL' : 'Show webhook URL'}
                  onClick={() => setShowWebhook((value) => !value)}
                >
                  {showWebhook ? <EyeOff size={16} aria-hidden="true" /> : <Eye size={16} aria-hidden="true" />}
                </button>
              </div>
            </Field>
            <div className="np-form-grid np-form-grid-2">
              <Field label="Report theme">
                <Select
                  aria-label="Report theme"
                  value={discord.reportTheme ?? 'midnight'}
                  onChange={(value) => setPath('settings.discord.reportTheme', value)}
                  options={REPORT_THEMES}
                />
              </Field>
              <Field label="Bot prefix">
                <TextInput
                  value={discord.botPrefix ?? '!'}
                  maxLength={3}
                  onChange={(event) => setPath('settings.discord.botPrefix', event.target.value)}
                  aria-label="Discord bot prefix"
                  inputSize="sm"
                />
              </Field>
            </div>
            <Toggle
              label="Hourly report"
              description="Post a summary every hour while a session is running"
              checked={discord.hourlyReport !== false}
              onChange={(checked) => setPath('settings.discord.hourlyReport', checked)}
            />
            <div className="np-inline-actions">
              <button
                type="button"
                className="np-btn np-btn-primary"
                onClick={() => void generatePreview()}
                disabled={previewing}
              >
                <Send size={14} aria-hidden="true" />
                {previewing ? 'Generating…' : 'Preview report (no send)'}
              </button>
              {preview ? (
                <button type="button" className="np-btn" onClick={() => void copyText(preview, 'Report preview')}>
                  <Copy size={14} aria-hidden="true" />
                  Copy preview
                </button>
              ) : null}
            </div>
            {webhookConfigured ? (
              <p className="np-hint">
                <Badge tone="warn">Webhook configured</Badge> The URL is masked everywhere and redacted from exports.
              </p>
            ) : null}
          </div>
          <div className="np-report-preview">
            <div className="np-subsection-head">
              <h3 className="np-subsection-title">Sanitized report preview</h3>
              <Badge tone="ok">Secrets redacted</Badge>
            </div>
            <pre className="np-code-block np-report-pre" data-testid="report-preview">
              {preview ?? buildLocalPreview()}
            </pre>
          </div>
        </div>
      </Card>
    </div>
  );
}
