// Loopback IPC transport for the NectarPilot UI.
// - Resolves connection info from Tauri (`window.__TAURI_INTERNALS__.invoke`)
//   or from `?token=` / sessionStorage `np:ipc_token` / same-origin loopback.
// - Synchronises reactive state over WebSocket `/ws/state`.
// - Calls the HTTP JSON-RPC endpoint `POST /api/rpc`.
// - Falls back to a fully interactive offline preview backed by mock state.

import { createMockRpc, createMockState } from './mockState';
import { ROOT_NAMES, type PathChange, type PathOp, type Store } from './store';

export type IpcStatus = 'connecting' | 'live' | 'offline';

export interface StatusSnapshot {
  status: IpcStatus;
  detail: string;
  offline: boolean;
}

export interface ConnectionInfo {
  baseUrl: string;
  wsUrl: string;
  token: string;
}

export interface RpcErrorBody {
  code?: string;
  message?: string;
}

export class IpcRpcError extends Error {
  code: string;
  constructor(code: string, message: string) {
    super(message);
    this.name = 'IpcRpcError';
    this.code = code;
  }
}

interface TauriInvoke {
  invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: TauriInvoke;
    __TAURI__?: { core?: { invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown> } };
  }
}

export interface IpcClientOptions {
  forceOffline?: boolean;
  probeTimeoutMs?: number;
  reconnectBaseMs?: number;
  reconnectMaxAttempts?: number;
  seedMockWhenOffline?: boolean;
  fetchImpl?: typeof fetch;
  WebSocketImpl?: typeof WebSocket;
}

const TOKEN_STORAGE_KEY = 'np:ipc_token';

function safeSessionGet(key: string): string | null {
  try {
    return window.sessionStorage.getItem(key);
  } catch {
    return null;
  }
}

function safeSessionSet(key: string, value: string): void {
  try {
    window.sessionStorage.setItem(key, value);
  } catch {
    // Storage may be unavailable in hardened contexts.
  }
}

function buildWebSocketUrl(baseUrl: string, token: string): string {
  let url: URL;
  try {
    url = new URL(baseUrl, typeof window !== 'undefined' ? window.location.href : 'http://127.0.0.1:39124');
  } catch {
    url = new URL('http://127.0.0.1:39124');
  }
  const protocol = url.protocol === 'https:' || url.protocol === 'wss:' ? 'wss:' : 'ws:';
  const query = token ? `?token=${encodeURIComponent(token)}` : '';
  return `${protocol}//${url.host}/ws/state${query}`;
}

function normalizeConnection(raw: unknown): ConnectionInfo | null {
  if (!raw || typeof raw !== 'object') return null;
  const record = raw as Record<string, unknown>;
  const token = String(record.token ?? record.bearer_token ?? record.bearerToken ?? '');
  let baseUrl = record.base_url ?? record.baseUrl ?? record.url ?? record.ipc_url ?? record.ipcUrl ?? record.origin;
  if (!baseUrl && typeof record.port === 'number') {
    baseUrl = `http://127.0.0.1:${record.port}`;
  }
  if (typeof baseUrl !== 'string' || !baseUrl) return null;
  const explicitWs = record.ws_url ?? record.wsUrl;
  const wsUrl =
    typeof explicitWs === 'string' && explicitWs
      ? explicitWs
      : buildWebSocketUrl(baseUrl, token);
  return { baseUrl: baseUrl.replace(/\/+$/, ''), wsUrl, token };
}

/**
 * Resolve the loopback IPC connection dynamically.
 * Returns null when no endpoint/token can be discovered (offline preview).
 */
export async function resolveConnection(options: IpcClientOptions = {}): Promise<ConnectionInfo | null> {
  if (options.forceOffline) return null;
  if (typeof window === 'undefined') return null;

  const tauriInvoke =
    window.__TAURI_INTERNALS__?.invoke ?? window.__TAURI__?.core?.invoke ?? undefined;
  if (typeof tauriInvoke === 'function') {
    try {
      const info = await tauriInvoke('get_ipc_connection');
      const normalized = normalizeConnection(info);
      if (normalized) return normalized;
    } catch {
      return null;
    }
    return null;
  }

  let params: URLSearchParams;
  try {
    params = new URLSearchParams(window.location.search);
  } catch {
    return null;
  }
  const urlToken = params.get('token');
  let token = urlToken ?? safeSessionGet(TOKEN_STORAGE_KEY) ?? '';
  if (urlToken) {
    token = urlToken;
    safeSessionSet(TOKEN_STORAGE_KEY, urlToken);
  }
  const ipcParam = params.get('ipc');
  const baseUrl = ipcParam && ipcParam.trim() ? ipcParam.trim() : window.location.origin;
  if (!baseUrl || baseUrl === 'null') return null;
  return {
    baseUrl: baseUrl.replace(/\/+$/, ''),
    wsUrl: buildWebSocketUrl(baseUrl, token),
    token,
  };
}

async function fetchWithTimeout(
  fetchImpl: typeof fetch,
  input: string,
  init: RequestInit,
  timeoutMs: number,
): Promise<Response> {
  if (typeof AbortController === 'undefined') {
    return fetchImpl(input, init);
  }
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    return await fetchImpl(input, { ...init, signal: controller.signal });
  } finally {
    clearTimeout(timer);
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function numeric(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined;
}

function clientIdOf(record: Record<string, unknown>): string | undefined {
  const raw = record.client_id ?? record.clientId;
  return typeof raw === 'string' && raw ? raw : undefined;
}

export class IpcClient {
  readonly store: Store;
  readonly clientId: string;
  private readonly options: IpcClientOptions;
  private readonly mockRpc: ReturnType<typeof createMockRpc>;
  private readonly fetchImpl?: typeof fetch;

  private status: IpcStatus = 'connecting';
  private detail = 'Checking local loopback IPC…';
  private connection: ConnectionInfo | null = null;
  private socket: WebSocket | null = null;
  private disposed = false;
  private reconnectAttempts = 0;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private initialTimer: ReturnType<typeof setTimeout> | null = null;
  private lastResyncRequest = 0;
  private receivedInitialState = false;
  private readonly sentIds = new Set<number>();
  private readonly statusListeners = new Set<(snapshot: StatusSnapshot) => void>();

  constructor(store: Store, options: IpcClientOptions = {}) {
    this.store = store;
    this.options = options;
    this.mockRpc = createMockRpc(store);
    this.fetchImpl =
      options.fetchImpl ?? (typeof fetch === 'function' ? fetch.bind(globalThis) : undefined);
    const random = Math.random().toString(36).slice(2, 8);
    this.clientId = `ui-${random}`;
  }

  getStatus(): IpcStatus {
    return this.status;
  }

  getDetail(): string {
    return this.detail;
  }

  getStatusSnapshot(): StatusSnapshot {
    return { status: this.status, detail: this.detail, offline: this.status === 'offline' };
  }

  getConnection(): ConnectionInfo | null {
    return this.connection;
  }

  isOffline(): boolean {
    return this.status === 'offline';
  }

  onStatus(listener: (snapshot: StatusSnapshot) => void): () => void {
    this.statusListeners.add(listener);
    return () => {
      this.statusListeners.delete(listener);
    };
  }

  private setStatus(status: IpcStatus, detail: string): void {
    if (this.status === status && this.detail === detail) return;
    this.status = status;
    this.detail = detail;
    const snapshot = this.getStatusSnapshot();
    for (const listener of Array.from(this.statusListeners)) {
      try {
        listener(snapshot);
      } catch (error) {
        console.error('NectarPilot status listener failed', error);
      }
    }
  }

  private storeIsEmpty(): boolean {
    return ROOT_NAMES.every((root) => {
      const value = this.store.snapshotRoot(root);
      return isRecord(value) && Object.keys(value).length === 0;
    });
  }

  private goOffline(reason: string): void {
    this.clearTimers();
    if (this.socket) {
      const socket = this.socket;
      this.socket = null;
      try {
        socket.close();
      } catch {
        // Ignore close errors while switching to offline preview.
      }
    }
    this.connection = null;
    const shouldSeed = this.options.seedMockWhenOffline !== false;
    if (shouldSeed && this.storeIsEmpty()) {
      this.store.applyRuntimeSnapshot(createMockState(), 0);
    }
    const suffix = reason ? ` — ${reason}` : '';
    this.setStatus('offline', `Offline Preview (Dry-Run)${suffix}`);
  }

  /**
   * Resolve a connection, probe `Control.Status`, then start WebSocket sync.
   * Never throws: failures fall back to the offline preview state.
   */
  async connect(): Promise<void> {
    if (this.disposed) return;
    const isTestEnv =
      typeof import.meta !== 'undefined' && !!import.meta.env && import.meta.env.MODE === 'test';
    const forceOfflineEnv =
      this.options.forceOffline === true || (isTestEnv && !this.options.fetchImpl);
    if (forceOfflineEnv || typeof window === 'undefined' || typeof this.fetchImpl !== 'function') {
      this.goOffline('no local backend detected');
      return;
    }

    this.setStatus('connecting', 'Checking local loopback IPC…');
    let info: ConnectionInfo | null = null;
    try {
      info = await resolveConnection(this.options);
    } catch {
      info = null;
    }
    if (this.disposed) return;
    if (!info) {
      this.goOffline('no local backend detected');
      return;
    }

    const timeout = this.options.probeTimeoutMs ?? 900;
    let reachable = false;
    try {
      const response = await fetchWithTimeout(
        this.fetchImpl,
        `${info.baseUrl}/api/rpc`,
        {
          method: 'POST',
          headers: this.rpcHeaders(info),
          body: JSON.stringify({ namespace: 'Control', method: 'Status', params: {} }),
        },
        timeout,
      );
      if (response.ok) {
        const json: unknown = await response.json();
        reachable = isRecord(json) && json.ok === true;
      }
    } catch {
      reachable = false;
    }
    if (this.disposed) return;

    if (!reachable) {
      this.goOffline('loopback IPC not reachable');
      return;
    }

    this.connection = info;
    this.reconnectAttempts = 0;
    this.setStatus('live', 'Live loopback IPC');
    this.openSocket();
  }

  private rpcHeaders(info: ConnectionInfo): Record<string, string> {
    const headers: Record<string, string> = { 'Content-Type': 'application/json' };
    if (info.token) headers.Authorization = `Bearer ${info.token}`;
    return headers;
  }

  private openSocket(): void {
    if (this.disposed || !this.connection) return;
    const WebSocketImpl = this.options.WebSocketImpl ?? (typeof WebSocket !== 'undefined' ? WebSocket : undefined);
    if (!WebSocketImpl) return;
    let socket: WebSocket;
    try {
      socket = new WebSocketImpl(this.connection.wsUrl);
    } catch {
      this.scheduleReconnect();
      return;
    }
    this.socket = socket;

    socket.onopen = () => {
      if (this.socket !== socket || this.disposed) return;
      this.reconnectAttempts = 0;
      this.receivedInitialState = false;
      this.setStatus('live', 'Live loopback IPC');
      if (this.initialTimer) clearTimeout(this.initialTimer);
      this.initialTimer = setTimeout(() => {
        if (this.socket === socket && !this.receivedInitialState) {
          this.sendRaw({ op: 'request_resync' });
        }
      }, 1200);
    };

    socket.onmessage = (event: MessageEvent) => {
      if (this.socket !== socket || this.disposed) return;
      if (this.initialTimer) {
        clearTimeout(this.initialTimer);
        this.initialTimer = null;
      }
      let payload: unknown;
      try {
        payload = typeof event.data === 'string' ? JSON.parse(event.data) : null;
      } catch {
        return;
      }
      if (isRecord(payload)) this.handleServerMessage(payload);
    };

    socket.onerror = () => {
      // onclose will schedule the reconnect with backoff.
    };

    socket.onclose = () => {
      if (this.socket !== socket) return;
      this.socket = null;
      if (this.disposed) return;
      this.scheduleReconnect();
    };
  }

  private scheduleReconnect(): void {
    if (this.disposed) return;
    const maxAttempts = this.options.reconnectMaxAttempts ?? 6;
    if (this.reconnectAttempts >= maxAttempts) {
      this.goOffline('loopback IPC connection lost');
      return;
    }
    const base = this.options.reconnectBaseMs ?? 500;
    const delay = Math.min(10_000, base * 2 ** this.reconnectAttempts) + Math.floor(Math.random() * 200);
    this.reconnectAttempts += 1;
    this.setStatus('connecting', `Reconnecting to loopback IPC (attempt ${this.reconnectAttempts}/${maxAttempts})…`);
    if (this.reconnectTimer) clearTimeout(this.reconnectTimer);
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      this.openSocket();
    }, delay);
  }

  private clearTimers(): void {
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    if (this.initialTimer) {
      clearTimeout(this.initialTimer);
      this.initialTimer = null;
    }
  }

  private sendRaw(payload: Record<string, unknown>): boolean {
    const socket = this.socket;
    if (!socket || socket.readyState !== 1) return false;
    try {
      socket.send(JSON.stringify(payload));
      return true;
    } catch {
      return false;
    }
  }

  private handleServerMessage(msg: Record<string, unknown>): void {
    const event = typeof msg.event === 'string' ? msg.event : '';
    const messageId = numeric(msg.id);
    const messageClientId = clientIdOf(msg);

    const isOwnEcho = (): boolean => {
      if (messageClientId && messageClientId === this.clientId) {
        if (messageId !== undefined) this.sentIds.delete(messageId);
        return true;
      }
      if (messageId !== undefined && this.sentIds.has(messageId)) {
        this.sentIds.delete(messageId);
        return true;
      }
      return false;
    };

    const applyRemoteOp = (op: PathOp): void => {
      this.store.applyPreloadBatch([op]);
    };

    switch (event) {
      case 'preload_batch': {
        const ops = Array.isArray(msg.ops) ? (msg.ops as PathOp[]) : [];
        if (!this.receivedInitialState) {
          this.store.resetRoots(undefined, false);
          this.receivedInitialState = true;
        }
        this.store.applyPreloadBatch(ops, numeric(msg.counter));
        this.sendRaw({ op: 'ack_preload' });
        break;
      }
      case 'runtime_snapshot': {
        const roots = isRecord(msg.roots) ? msg.roots : {};
        this.receivedInitialState = true;
        this.store.applyRuntimeSnapshot(roots, numeric(msg.counter));
        break;
      }
      case 'set':
      case 'append':
      case 'delete': {
        if (isOwnEcho()) break;
        const path = typeof msg.path === 'string' ? msg.path : '';
        if (!path) break;
        applyRemoteOp({
          op: event,
          path,
          ...(event === 'delete' ? {} : { value: msg.value }),
          ...(messageId !== undefined ? { id: messageId } : {}),
          ...(messageClientId ? { client_id: messageClientId } : {}),
        });
        break;
      }
      case 'rollback': {
        if (isOwnEcho()) break;
        const path = typeof msg.path === 'string' ? msg.path : '';
        if (!path) break;
        const hasValue = Object.prototype.hasOwnProperty.call(msg, 'value') && msg.value !== undefined;
        applyRemoteOp({
          op: 'rollback',
          path,
          ...(hasValue ? { value: msg.value } : {}),
          ...(messageId !== undefined ? { id: messageId } : {}),
          ...(messageClientId ? { client_id: messageClientId } : {}),
        });
        break;
      }
      case 'resync': {
        this.store.setCounter(numeric(msg.counter) ?? this.store.getCounter());
        const now = Date.now();
        if (now - this.lastResyncRequest > 1000) {
          this.lastResyncRequest = now;
          this.sendRaw({ op: 'request_resync' });
        }
        break;
      }
      case 'counter_resync': {
        this.store.setCounter(numeric(msg.counter) ?? 0);
        break;
      }
      case 'engine_state': {
        const current = this.store.getPath('state.engine');
        const base = isRecord(current) ? current : {};
        const next: Record<string, unknown> = { ...base };
        if (typeof msg.state === 'string') next.status = msg.state;
        if (typeof msg.dry_run === 'boolean') next.dry_run = msg.dry_run;
        if (typeof msg.kill_switch === 'boolean') next.kill_switch = msg.kill_switch;
        for (const [key, value] of Object.entries(msg)) {
          if (key === 'event' || key === 'state' || key === 'dry_run' || key === 'kill_switch') continue;
          next[key] = value;
        }
        applyRemoteOp({ op: 'set', path: 'state.engine', value: next });
        break;
      }
      case 'remote_session': {
        const active = msg.active === true;
        const permission = msg.permission === 'view' || msg.permission === 'control' ? msg.permission : null;
        applyRemoteOp({
          op: 'set',
          path: 'state.remote_session',
          value: {
            active,
            permission: active ? permission : null,
            guest: typeof msg.guest === 'string' ? msg.guest : '',
            since: typeof msg.since === 'string' ? msg.since : active ? new Date().toISOString() : null,
          },
        });
        break;
      }
      case 'log': {
        const entry = {
          id: `log-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
          ts: typeof msg.ts === 'string' ? msg.ts : new Date().toISOString(),
          level: typeof msg.level === 'string' ? msg.level : 'info',
          source: typeof msg.source === 'string' ? msg.source : 'engine',
          message: typeof msg.message === 'string' ? msg.message : '',
        };
        applyRemoteOp({ op: 'append', path: 'state.logs', value: entry });
        break;
      }
      default:
        break;
    }
  }

  private forward(change: PathChange, payload: Record<string, unknown>): void {
    if (this.status !== 'live' || !this.socket) return;
    this.sentIds.add(change.id);
    if (this.sentIds.size > 512) {
      const oldest = this.sentIds.values().next().value;
      if (typeof oldest === 'number') this.sentIds.delete(oldest);
    }
    if (!this.sendRaw(payload)) {
      this.sentIds.delete(change.id);
    }
  }

  /** Local set mutation forwarded to the server as `set_client` when live. */
  setPath(path: string, value: unknown): PathChange {
    if (this.disposed || this.status === 'live') {
      const change = this.store.setPath(path, value, this.clientId);
      this.forward(change, {
        op: 'set_client',
        path,
        value: change.value,
        id: change.id,
        client_id: this.clientId,
      });
      return change;
    }
    return this.store.setPath(path, value, this.clientId);
  }

  /** Local append mutation forwarded as `append_client` when live. */
  appendPath(path: string, value: unknown): PathChange {
    if (this.disposed || this.status === 'live') {
      const change = this.store.appendPath(path, value, this.clientId);
      this.forward(change, {
        op: 'append_client',
        path,
        value: change.value,
        id: change.id,
        client_id: this.clientId,
      });
      return change;
    }
    return this.store.appendPath(path, value, this.clientId);
  }

  /** Local delete mutation forwarded as `delete_client` when live. */
  deletePath(path: string): PathChange {
    if (this.disposed || this.status === 'live') {
      const change = this.store.deletePath(path, this.clientId);
      this.forward(change, {
        op: 'delete_client',
        path,
        id: change.id,
        client_id: this.clientId,
      });
      return change;
    }
    return this.store.deletePath(path, this.clientId);
  }

  /** Roll back a change locally and mirror it to the server. */
  rollback(change: PathChange): PathChange {
    const result = this.store.rollback(change);
    if (this.status === 'live' && this.socket) {
      if (result.value !== undefined) {
        this.forward(result, {
          op: 'set_client',
          path: change.path,
          value: result.value,
          id: result.id,
          client_id: this.clientId,
        });
      } else {
        this.forward(result, {
          op: 'delete_client',
          path: change.path,
          id: result.id,
          client_id: this.clientId,
        });
      }
    }
    return result;
  }

  /** JSON-RPC call. Routes to the offline mock adapter when not live. */
  async rpc<T = unknown>(namespace: string, method: string, params?: Record<string, unknown>): Promise<T> {
    if (this.status !== 'live' || !this.connection) {
      return (await this.mockRpc(namespace, method, params)) as T;
    }
    if (typeof this.fetchImpl !== 'function') {
      return (await this.mockRpc(namespace, method, params)) as T;
    }
    const info = this.connection;
    let response: Response;
    try {
      response = await fetchWithTimeout(
        this.fetchImpl,
        `${info.baseUrl}/api/rpc`,
        {
          method: 'POST',
          headers: this.rpcHeaders(info),
          body: JSON.stringify({ namespace, method, params: params ?? {} }),
        },
        20_000,
      );
    } catch (error) {
      throw new IpcRpcError('network_error', error instanceof Error ? error.message : 'RPC request failed');
    }
    let json: unknown = null;
    try {
      json = await response.json();
    } catch {
      json = null;
    }
    if (!isRecord(json)) {
      throw new IpcRpcError('invalid_response', `RPC ${namespace}.${method} returned a non-JSON response.`);
    }
    if (json.ok === true) {
      return json.result as T;
    }
    const error = isRecord(json.error) ? (json.error as RpcErrorBody) : {};
    throw new IpcRpcError(
      typeof error.code === 'string' ? error.code : `http_${response.status}`,
      typeof error.message === 'string' ? error.message : `RPC ${namespace}.${method} failed.`,
    );
  }

  dispose(): void {
    this.disposed = true;
    this.clearTimers();
    this.statusListeners.clear();
    if (this.socket) {
      const socket = this.socket;
      this.socket = null;
      try {
        socket.close();
      } catch {
        // Ignore.
      }
    }
  }
}
