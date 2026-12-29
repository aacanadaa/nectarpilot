// Secret redaction helpers used by preset exports, diagnostics bundles,
// webhook previews, and the remote-control audit log.

import { cloneValue } from './store';

const SENSITIVE_EXACT = new Set([
  'token',
  'bearer',
  'webhook',
  'webhook_url',
  'webhookurl',
  'private_server_link',
  'privateserverlink',
  'secret',
  'password',
  'api_key',
  'apikey',
  'join_code',
  'joincode',
  'pair_code',
  'pairing_code',
  'authorization',
  'session_token',
  'auth_token',
  'access_token',
  'refresh_token',
  'ipc_token',
  'bot_token',
  'psk',
]);

const SENSITIVE_SUFFIXES = [
  '_token',
  '_secret',
  '_password',
  '_webhook',
  '_webhook_url',
  '_api_key',
  '_join_code',
  '_pairing_code',
  '_private_server_link',
  '_bearer',
];

export function isSensitiveKey(key: string): boolean {
  const normalized = key.trim().toLowerCase();
  if (SENSITIVE_EXACT.has(normalized)) return true;
  if (SENSITIVE_SUFFIXES.some((suffix) => normalized.endsWith(suffix))) return true;
  // camelCase variants such as webhookUrl / privateServerLink / joinCode.
  const collapsed = normalized.replace(/[_\-\s]/g, '');
  return (
    collapsed === 'webhookurl' ||
    collapsed === 'privateserverlink' ||
    collapsed === 'joincode' ||
    collapsed === 'pairingcode' ||
    collapsed === 'apikey' ||
    collapsed === 'sessiontoken' ||
    collapsed === 'authtoken' ||
    collapsed === 'accesstoken' ||
    collapsed === 'refreshtoken' ||
    collapsed === 'ipctoken' ||
    collapsed === 'bottoken' ||
    collapsed.endsWith('webhookurl') ||
    collapsed.endsWith('privatelinkcode') ||
    collapsed.endsWith('privateServerLink'.toLowerCase())
  );
}

const REDACTED = '[REDACTED]';

function redactInner(value: unknown, seen: WeakSet<object>): unknown {
  if (value === null || typeof value !== 'object') return value;
  if (seen.has(value)) return '[Circular]';
  seen.add(value);
  if (Array.isArray(value)) {
    return value.map((entry) => redactInner(entry, seen));
  }
  const out: Record<string, unknown> = {};
  for (const [key, entry] of Object.entries(value as Record<string, unknown>)) {
    if (isSensitiveKey(key)) {
      out[key] = typeof entry === 'string' && entry.length === 0 ? '' : REDACTED;
    } else {
      out[key] = redactInner(entry, seen);
    }
  }
  return out;
}

/** Deep-clone `value`, replacing sensitive fields with `[REDACTED]`. */
export function redactSecrets<T>(value: T): T {
  return redactInner(cloneValue(value), new WeakSet()) as T;
}

/** Scrub common secret shapes from free-form text (logs, URLs, markdown). */
export function redactText(text: string): string {
  return text
    .replace(/Bearer\s+[A-Za-z0-9._~+\/=-]+/gi, `Bearer ${REDACTED}`)
    .replace(/([?&](?:token|access_token|auth|key|code)=)[^&\s]+/gi, `$1${REDACTED}`)
    .replace(/https?:\/\/(?:canary\.|ptb\.)?discord(?:app)?\.com\/api\/webhooks\/\d+\/[\w-]+/gi, `[REDACTED WEBHOOK]`)
    .replace(/(["']?(?:webhook_url|webhookUrl|private_server_link|privateServerLink|join_code|joinCode|token)["']?\s*[:=]\s*["'])[^"']+(["'])/gi, `$1${REDACTED}$2`)
    .replace(/roblox\.com\/games\/\d+\?privateServerLinkCode=[\w-]+/gi, 'roblox.com/games/[REDACTED]')
    .replace(/(privateServerLinkCode=)[\w-]+/gi, `$1${REDACTED}`);
}

/** Pretty-printed, fully redacted JSON preview safe to show or copy. */
export function redactedJsonPreview(value: unknown): string {
  return redactText(JSON.stringify(redactSecrets(value), null, 2));
}
