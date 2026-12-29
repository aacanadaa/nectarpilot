import { useState, type FormEvent } from 'react';
import {
  ArrowRight,
  Ban,
  Check,
  Copy,
  Lock,
  Play,
  Radio,
  RefreshCw,
  Send,
  Shield,
  ShieldCheck,
  Square,
  Users,
  X,
} from 'lucide-react';
import { usePathValue } from '../lib/store';
import { useIpc } from '../lib/ipcContext';
import { useToast } from '../components/Toast';
import { Field, Select, TextInput, EmptyState, Kbd } from '../components/controls';
import { RELAY_ROLES } from '../lib/mockState';
import { FIELDS, fieldName } from '../lib/planters';
import { formatClock, timeAgo, uid } from '../lib/format';

interface RelayMember {
  id: string;
  name: string;
  role?: string;
  hive?: string;
  status?: string;
  trusted?: boolean;
  lastSeenSec?: number;
  preset?: string;
}

interface PendingRequest {
  id: string;
  name: string;
  requestedRole?: string;
  hive?: string;
  requestedAt?: string;
  note?: string;
}

interface BanEntry {
  id: string;
  name: string;
  reason?: string;
  at?: string;
}

interface RedirectEntry {
  id: string;
  ts: string;
  from: string;
  to: string;
  by: string;
  reason?: string;
  status?: string;
}

interface RelayState {
  mode?: string;
  status?: string;
  bind?: string;
  port?: number;
  allowLan?: boolean;
  aead?: string;
  joinPolicy?: string;
  maxMembers?: number;
  selfHostedUrl?: string;
  code?: string;
  codeRotatedAt?: string;
  members?: RelayMember[];
  pending?: PendingRequest[];
  bans?: BanEntry[];
  redirects?: RedirectEntry[];
}

const STATUS_CLASS: Record<string, string> = {
  online: 'is-ok',
  idle: 'is-warn',
  offline: 'is-neutral',
};

const RELAY_STATUS_CLASS: Record<string, string> = {
  stopped: 'is-neutral',
  listening: 'is-honey',
  connected: 'is-ok',
};

const POLICY_OPTIONS = [
  { value: 'approval', label: 'Approval required' },
  { value: 'open', label: 'Open (squad code only)' },
  { value: 'trusted_only', label: 'Trusted identities only' },
];

const FIELD_OPTIONS = FIELDS.map((field) => ({ value: field.id, label: field.name }));
const ROLE_OPTIONS = RELAY_ROLES.map((role) => ({ value: role.id, label: role.label }));

const REDIRECT_CLASS: Record<string, string> = {
  applied: 'is-ok',
  queued: 'is-honey',
  skipped: 'is-neutral',
};

export function RelayWindow() {
  const { rpc, setPath, appendPath, status: ipcStatus } = useIpc();
  const { push } = useToast();
  const relay = usePathValue<RelayState>('state.relay', {});
  const remoteSession = usePathValue<{ active?: boolean; guest?: string; permission?: string | null }>(
    'state.remote_session',
    {},
  );
  const [busy, setBusy] = useState<string | null>(null);
  const [redirectFrom, setRedirectFrom] = useState('sunflower');
  const [redirectTo, setRedirectTo] = useState('blue_flower');
  const [redirectReason, setRedirectReason] = useState('');

  const members = relay.members ?? [];
  const pending = relay.pending ?? [];
  const bans = relay.bans ?? [];
  const redirects = relay.redirects ?? [];
  const status = relay.status ?? 'stopped';
  const maxMembers = relay.maxMembers ?? 8;
  const onlineCount = members.filter((member) => member.status === 'online').length;
  const allowLan = Boolean(relay.allowLan);

  const run = async (key: string, action: () => Promise<unknown>, message?: string) => {
    if (busy) return;
    setBusy(key);
    try {
      await action();
      if (message) push(message, 'success');
    } catch (error) {
      push(error instanceof Error ? error.message : 'Relay action failed', 'error');
    } finally {
      setBusy(null);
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

  const sendRedirect = (event: FormEvent) => {
    event.preventDefault();
    if (redirectFrom === redirectTo) {
      push('Source and target field must differ.', 'warn');
      return;
    }
    appendPath('state.relay.redirects', {
      id: uid('red'),
      ts: new Date().toISOString(),
      from: redirectFrom,
      to: redirectTo,
      by: 'Host',
      reason: redirectReason.trim() || 'Manual redirect',
      status: 'queued',
    });
    setRedirectReason('');
    push(`Redirect queued: ${fieldName(redirectFrom)} → ${fieldName(redirectTo)}.`, 'success');
  };

  const sortedRedirects = [...redirects].sort((a, b) => (a.ts < b.ts ? 1 : -1));

  return (
    <div className="np-window np-relay-window" data-window="relay">
      <header className="np-window-header">
        <div className="np-window-title">
          <span className="np-brand-mark np-brand-mark-sm" aria-hidden="true">
            <Users size={24} />
          </span>
          <div>
            <h1 className="np-window-heading">Squads &amp; Relay Manager</h1>
            <p className="np-window-subtitle">
              Loopback-first multi-account coordination · 8 roles · approval-gated joins
            </p>
          </div>
        </div>
        <div className="np-window-header-actions">
          {ipcStatus.offline ? (
            <span className="np-status-text is-honey" title={ipcStatus.detail}>
              <span className="np-status-dot" aria-hidden="true" />
              Offline Preview (Dry-Run)
            </span>
          ) : (
            <span className="np-status-text is-ok">
              <span className="np-status-dot" aria-hidden="true" />
              {ipcStatus.status === 'live' ? 'Live Loopback IPC' : 'Connecting…'}
            </span>
          )}
          <a className="np-btn np-btn-sm" href="./" target="_blank" rel="noopener noreferrer">
            Open Main Window
          </a>
        </div>
      </header>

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
          <button
            type="button"
            className="np-btn np-btn-sm np-btn-danger"
            onClick={() => void run('end-remote', () => rpc('Relay', 'EndRemoteSession'), 'Remote session ended.')}
            disabled={busy !== null}
          >
            End Session
          </button>
        </div>
      ) : null}

      <div className="np-instrument-strip np-relay-status-strip" role="status" aria-label="Relay status summary">
        <span className="np-instrument-item">
          <span className={`np-status-text ${RELAY_STATUS_CLASS[status] ?? 'is-neutral'}`}>
            <span className="np-status-dot" aria-hidden="true" />
            Relay {status}
          </span>
        </span>
        <span className="np-instrument-item">
          <Lock size={14} aria-hidden="true" className="np-meta-ok" />
          AEAD · ChaCha20-Poly1305 + HKDF-SHA256
        </span>
        <span className="np-instrument-item">
          <ShieldCheck size={14} aria-hidden="true" className={allowLan ? 'np-meta-danger' : 'np-meta-ok'} />
          <span className={allowLan ? 'np-meta-danger' : undefined}>
            {allowLan ? 'LAN enabled (AEAD enforced)' : `Loopback only · ${relay.bind ?? '127.0.0.1'}:${relay.port ?? 39123}`}
          </span>
        </span>
        <span className="np-instrument-item">
          <Users size={14} aria-hidden="true" />
          {onlineCount} online · {members.length}/{maxMembers} members
        </span>
      </div>

      <div className="np-relay-grid">
        <section className="np-card" aria-label="Join code and relay controls">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <Radio size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Squad pairing</h2>
                <p className="np-card-subtitle">Share the join code over a trusted channel. Rotate it any time.</p>
              </div>
            </div>
            <span className="np-meta-text">{relay.mode ?? 'local'} mode</span>
          </header>
          <div className="np-card-body">
            <div className="np-join-code-box">
              <div>
                <p className="np-kicker">Join code</p>
                <p className="np-join-code" data-testid="relay-join-code">
                  {relay.code ?? '—'}
                </p>
                <p className="np-hint">
                  {relay.codeRotatedAt ? `Rotated ${timeAgo(relay.codeRotatedAt)}` : 'Pairing code derives the AEAD key.'}
                </p>
              </div>
              <div className="np-join-code-actions">
                <button
                  type="button"
                  className="np-btn np-btn-sm"
                  onClick={() => void copyText(relay.code ?? '', 'Join code')}
                >
                  <Copy size={13} aria-hidden="true" /> Copy
                </button>
                <button
                  type="button"
                  className="np-btn np-btn-sm np-btn-primary"
                  onClick={() =>
                    void run('rotate', () => rpc('Relay', 'RotateCode'), 'Join code rotated; old code invalidated.')
                  }
                  disabled={busy !== null}
                >
                  <RefreshCw size={13} aria-hidden="true" /> Rotate code
                </button>
              </div>
            </div>

            <div className="np-relay-actions">
              <button
                type="button"
                className="np-btn np-btn-primary"
                onClick={() => void run('start', () => rpc('Relay', 'StartLocal'), 'Local relay listening on loopback.')}
                disabled={busy !== null}
              >
                <Play size={14} aria-hidden="true" /> Start local
              </button>
              <button
                type="button"
                className="np-btn"
                onClick={() => void run('connect', () => rpc('Relay', 'Connect'), 'Connected to relay channel.')}
                disabled={busy !== null}
              >
                <Radio size={14} aria-hidden="true" /> Connect
              </button>
              <button
                type="button"
                className="np-btn"
                onClick={() => void run('disconnect', () => rpc('Relay', 'Disconnect'), 'Disconnected.')}
                disabled={busy !== null}
              >
                <Square size={13} aria-hidden="true" /> Disconnect
              </button>
              <button
                type="button"
                className="np-btn np-btn-ghost"
                onClick={() => void run('stop', () => rpc('Relay', 'StopLocal'), 'Local relay stopped.')}
                disabled={busy !== null}
              >
                Stop
              </button>
            </div>

            <div className="np-form-grid np-form-grid-2">
              <Field label="Join policy">
                <Select
                  aria-label="Relay join policy"
                  value={relay.joinPolicy ?? 'approval'}
                  onChange={(value) => {
                    setPath('settings.networking.joinPolicy', value);
                    void run('policy', () => rpc('Relay', 'SetPolicy', { policy: value }), `Join policy set to ${value}.`);
                  }}
                  options={POLICY_OPTIONS}
                />
              </Field>
              <div className="np-relay-stat">
                <span className="np-kicker">Encryption</span>
                <span>
                  <Lock size={12} aria-hidden="true" /> {relay.aead ?? 'chacha20-poly1305'}
                </span>
                <span className="np-hint">Nonce + monotonic sequence counter (anti-replay)</span>
              </div>
            </div>

            <p className="np-hint">
              <Kbd>Default</Kbd> Bind address is locked to 127.0.0.1. LAN relay requires opt-in plus AEAD in Settings →
              Networking. Remote control is separate and approval-gated.
            </p>
          </div>
        </section>

        <section className="np-card" aria-label="Squad roles">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <Shield size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Squad roles</h2>
                <p className="np-card-subtitle">Eight coordination roles with allowlisted commands.</p>
              </div>
            </div>
            <span className="np-meta-text">8 roles</span>
          </header>
          <div className="np-card-body">
            <div className="np-role-grid">
              {RELAY_ROLES.map((role) => {
                const assigned = members.filter((member) => member.role === role.id).length;
                return (
                  <div key={role.id} className={`np-role-card${assigned > 0 ? ' is-filled' : ''}`}>
                    <div className="np-role-head">
                      <strong>{role.label}</strong>
                      <span className={`np-meta-text${assigned > 0 ? ' np-meta-accent' : ''}`}>{assigned}</span>
                    </div>
                    <p className="np-hint">{role.description}</p>
                  </div>
                );
              })}
            </div>
          </div>
        </section>

        <section className="np-card np-relay-wide" aria-label="Connected members">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <Users size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Connected members</h2>
                <p className="np-card-subtitle">Assign roles, trust identities, or ban disruptive accounts.</p>
              </div>
            </div>
            <span className="np-meta-text">{members.length} members</span>
          </header>
          <div className="np-card-body">
            {members.length === 0 ? (
              <EmptyState icon={<Users size={22} />} title="No squad members yet" hint="Approve a pending join request to get started." />
            ) : (
              <ul className="np-member-list">
                {members.map((member, index) => (
                  <li key={member.id} className="np-member-row">
                    <span className={`np-member-avatar${member.status === 'online' ? ' is-online' : ''}`} aria-hidden="true">
                      {(member.name ?? '?').slice(0, 1).toUpperCase()}
                    </span>
                    <div className="np-member-main">
                      <span className="np-member-name">
                        {member.name}
                        {member.trusted ? (
                          <span className="np-status-text is-ok">
                            <ShieldCheck size={13} aria-hidden="true" />
                            Trusted
                          </span>
                        ) : (
                          <span className="np-meta-text">New</span>
                        )}
                      </span>
                      <span className="np-hint">
                        {member.hive ?? 'blue'} hive · {member.preset ?? 'Default'} preset ·{' '}
                        {member.status === 'online'
                          ? `seen ${member.lastSeenSec ?? 0}s ago`
                          : member.status === 'idle'
                            ? 'idle'
                            : 'offline'}
                      </span>
                    </div>
                    <span className={`np-status-text ${STATUS_CLASS[member.status ?? 'offline'] ?? 'is-neutral'}`}>
                      <span className="np-status-dot" aria-hidden="true" />
                      {member.status ?? 'offline'}
                    </span>
                    <Select
                      aria-label={`Role for ${member.name}`}
                      value={member.role ?? 'gatherer'}
                      onChange={(value) => setPath(`state.relay.members.${index}.role`, value)}
                      options={ROLE_OPTIONS}
                      className="np-select-sm np-member-role"
                    />
                    <div className="np-member-actions">
                      {!member.trusted ? (
                        <button
                          type="button"
                          className="np-btn np-btn-sm"
                          disabled={busy !== null}
                          onClick={() =>
                            void run('trust', () => rpc('Relay', 'TrustIdentity', { id: member.id }), `${member.name} trusted.`)
                          }
                        >
                          <ShieldCheck size={13} aria-hidden="true" /> Trust
                        </button>
                      ) : null}
                      <button
                        type="button"
                        className="np-btn np-btn-sm np-btn-ghost"
                        disabled={busy !== null || member.role === 'main'}
                        title={member.role === 'main' ? 'Cannot ban the host account' : `Ban ${member.name}`}
                        onClick={() =>
                          void run('ban', () => rpc('Relay', 'BanIdentity', { id: member.id, reason: 'Removed by host' }), `${member.name} banned.`)
                        }
                      >
                        <Ban size={13} aria-hidden="true" /> Ban
                      </button>
                    </div>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </section>

        <section className="np-card" aria-label="Pending join requests">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <Users size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Pending approvals</h2>
                <p className="np-card-subtitle">Joins wait here until you approve, trust, or deny them.</p>
              </div>
            </div>
            <span className={`np-meta-text${pending.length > 0 ? ' np-meta-accent' : ''}`}>{pending.length} pending</span>
          </header>
          <div className="np-card-body">
            {pending.length === 0 ? (
              <EmptyState icon={<Check size={22} />} title="Queue is clear" hint="No pending join requests." />
            ) : (
              <ul className="np-pending-list">
                {pending.map((request) => (
                  <li key={request.id} className="np-pending-row">
                    <div className="np-pending-main">
                      <span className="np-member-name">
                        {request.name}
                        <span className="np-meta-text">
                          {request.requestedRole ?? 'gatherer'} · {request.hive ?? 'blue'} hive
                        </span>
                      </span>
                      <span className="np-hint">
                        {request.note ?? 'Requests to join the squad'} · {timeAgo(request.requestedAt ?? new Date().toISOString())}
                      </span>
                    </div>
                    <div className="np-pending-actions">
                      <button
                        type="button"
                        className="np-btn np-btn-sm np-btn-primary"
                        disabled={busy !== null}
                        onClick={() =>
                          void run('approve', () => rpc('Relay', 'ApproveJoin', { id: request.id }), `${request.name} approved.`)
                        }
                      >
                        <Check size={13} aria-hidden="true" /> Approve
                      </button>
                      <button
                        type="button"
                        className="np-btn np-btn-sm"
                        disabled={busy !== null}
                        onClick={() =>
                          void run('trust-join', () => rpc('Relay', 'TrustIdentity', { id: request.id }), `${request.name} approved and trusted.`)
                        }
                      >
                        <ShieldCheck size={13} aria-hidden="true" /> Trust
                      </button>
                      <button
                        type="button"
                        className="np-btn np-btn-sm np-btn-ghost"
                        disabled={busy !== null}
                        onClick={() =>
                          void run('deny', () => rpc('Relay', 'DenyJoin', { id: request.id }), `${request.name} denied.`)
                        }
                      >
                        <X size={13} aria-hidden="true" /> Deny
                      </button>
                    </div>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </section>

        <section className="np-card" aria-label="Ban list">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <Ban size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Ban list</h2>
                <p className="np-card-subtitle">Banned identities are rejected at join time.</p>
              </div>
            </div>
            <span className="np-meta-text">{bans.length} banned</span>
          </header>
          <div className="np-card-body">
            {bans.length === 0 ? (
              <EmptyState icon={<ShieldCheck size={22} />} title="No bans" hint="Your squad stays open to approved friends." />
            ) : (
              <ul className="np-ban-list">
                {bans.map((entry) => (
                  <li key={entry.id} className="np-ban-row">
                    <Ban size={14} aria-hidden="true" />
                    <div>
                      <strong>{entry.name}</strong>
                      <p className="np-hint">
                        {entry.reason ?? 'Banned by host'}
                        {entry.at ? ` · ${timeAgo(entry.at)}` : ''}
                      </p>
                    </div>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </section>

        <section className="np-card np-relay-wide" aria-label="Field redirect log">
          <header className="np-card-header">
            <div className="np-card-heading">
              <span className="np-card-icon" aria-hidden="true">
                <ArrowRight size={17} />
              </span>
              <div>
                <h2 className="np-card-title">Field redirects</h2>
                <p className="np-card-subtitle">Coordinate the squad by redirecting all members to a new field.</p>
              </div>
            </div>
            <span className="np-meta-text">{redirects.length} entries</span>
          </header>
          <div className="np-card-body">
            <form className="np-redirect-form" onSubmit={sendRedirect}>
              <Field label="From field">
                <Select
                  aria-label="Redirect from field"
                  value={redirectFrom}
                  onChange={setRedirectFrom}
                  options={FIELD_OPTIONS}
                  className="np-select-sm"
                />
              </Field>
              <ArrowRight size={16} aria-hidden="true" className="np-redirect-arrow" />
              <Field label="To field">
                <Select
                  aria-label="Redirect to field"
                  value={redirectTo}
                  onChange={setRedirectTo}
                  options={FIELD_OPTIONS}
                  className="np-select-sm"
                />
              </Field>
              <Field label="Reason" className="np-grow">
                <TextInput
                  value={redirectReason}
                  onChange={(event) => setRedirectReason(event.target.value)}
                  placeholder="e.g. Blue boost active"
                  aria-label="Redirect reason"
                  inputSize="sm"
                />
              </Field>
              <button type="submit" className="np-btn np-btn-primary np-btn-sm">
                <Send size={13} aria-hidden="true" /> Send redirect
              </button>
            </form>

            {sortedRedirects.length === 0 ? (
              <EmptyState icon={<ArrowRight size={22} />} title="No redirects yet" hint="Send one above to move the squad." />
            ) : (
              <div className="np-table-scroll">
                <table className="np-data-table">
                  <thead>
                    <tr>
                      <th scope="col">Time</th>
                      <th scope="col">Redirect</th>
                      <th scope="col">By</th>
                      <th scope="col">Reason</th>
                      <th scope="col">Status</th>
                    </tr>
                  </thead>
                  <tbody>
                    {sortedRedirects.map((entry) => (
                      <tr key={entry.id}>
                        <td className="np-mono">{formatClock(entry.ts)}</td>
                        <td>
                          <span className="np-redirect-path">
                            {fieldName(entry.from)} <ArrowRight size={12} aria-hidden="true" /> {fieldName(entry.to)}
                          </span>
                        </td>
                        <td>{entry.by}</td>
                        <td>{entry.reason}</td>
                        <td>
                          <span className={`np-status-text ${REDIRECT_CLASS[entry.status ?? 'queued'] ?? 'is-neutral'}`}>
                            {entry.status ?? 'queued'}
                          </span>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        </section>
      </div>
    </div>
  );
}
