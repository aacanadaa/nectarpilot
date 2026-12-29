import { afterEach, describe, expect, it, vi } from 'vitest';
import { IpcClient, resolveConnection } from '../lib/ipc';
import { createStore } from '../lib/store';

class FakeSocket {
  static instances: FakeSocket[] = [];
  url: string;
  readyState = 0;
  sent: string[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;

  constructor(url: string) {
    this.url = url;
    FakeSocket.instances.push(this);
  }

  send(data: string): void {
    this.sent.push(data);
  }

  close(): void {
    this.readyState = 3;
  }

  serverSend(payload: unknown): void {
    this.onmessage?.({ data: JSON.stringify(payload) });
  }

  open(): void {
    this.readyState = 1;
    this.onopen?.();
  }
}

afterEach(() => {
  delete window.__TAURI_INTERNALS__;
  window.sessionStorage.clear();
  window.history.replaceState({}, '', '/');
  FakeSocket.instances = [];
});

describe('IPC connection resolution', () => {
  it('uses ?token= from the URL, persists it, and derives the ws url', async () => {
    window.history.replaceState({}, '', '/?token=secret-token&window=main');
    const info = await resolveConnection();
    expect(info).not.toBeNull();
    expect(info?.token).toBe('secret-token');
    expect(info?.baseUrl).toBe(window.location.origin);
    expect(info?.wsUrl).toBe(`ws://${new URL(window.location.origin).host}/ws/state?token=secret-token`);
    expect(window.sessionStorage.getItem('np:ipc_token')).toBe('secret-token');
  });

  it('reads a previously stored session token when no URL token is present', async () => {
    window.sessionStorage.setItem('np:ipc_token', 'stored-token');
    const info = await resolveConnection();
    expect(info?.token).toBe('stored-token');
    expect(info?.wsUrl).toContain('token=stored-token');
  });

  it('prefers the Tauri get_ipc_connection bridge when available', async () => {
    const invoke = vi.fn().mockResolvedValue({
      base_url: 'http://127.0.0.1:39124',
      token: 'tauri-token',
    });
    window.__TAURI_INTERNALS__ = { invoke };
    const info = await resolveConnection();
    expect(invoke).toHaveBeenCalledWith('get_ipc_connection');
    expect(info).toEqual({
      baseUrl: 'http://127.0.0.1:39124',
      token: 'tauri-token',
      wsUrl: 'ws://127.0.0.1:39124/ws/state?token=tauri-token',
    });
  });

  it('returns null when forced offline', async () => {
    expect(await resolveConnection({ forceOffline: true })).toBeNull();
  });
});

describe('IPC client offline adapter', () => {
  it('seeds mock state and serves all RPC namespaces offline', async () => {
    const store = createStore();
    const client = new IpcClient(store, { forceOffline: true });
    const states: string[] = [];
    const unsubscribe = client.onStatus((snapshot) => states.push(snapshot.status));
    await client.connect();
    expect(client.getStatus()).toBe('offline');
    expect(client.getDetail()).toMatch(/^Offline Preview \(Dry-Run\)/);
    expect(states).toContain('offline');
    unsubscribe();

    // Mock roots seeded.
    expect(store.getPath('settings.capture.dryRun')).toBe(true);
    expect(store.getPath('state.engine.status')).toBe('idle');
    expect((store.getPath('pathtest.recordings') as unknown[]).length).toBeGreaterThanOrEqual(2);

    // Control actions.
    await client.rpc('Control', 'Start');
    expect(store.getPath('state.engine.status')).toBe('running');
    await client.rpc('Control', 'KillSwitch');
    expect(store.getPath('state.engine.kill_switch')).toBe(true);
    await expect(client.rpc('Control', 'Start')).rejects.toThrow(/Kill switch/);
    await client.rpc('Control', 'ResetKillSwitch');
    expect(store.getPath('state.engine.kill_switch')).toBe(false);

    // Preset CRUD offline.
    await client.rpc('Preset', 'Create', { name: 'Offline Preset' });
    expect(store.getPath("settings.presets['Offline Preset']")).toBeTruthy();
    const exported = await client.rpc<string>('Preset', 'ExportSanitized', { name: 'Offline Preset' });
    expect(exported).toContain('nectarpilot.preset.v1');

    // Relay approval offline.
    await client.rpc('Relay', 'StartLocal');
    expect(store.getPath('state.relay.status')).toBe('listening');
    await client.rpc('Relay', 'ApproveJoin', { id: 'p-dewdrop' });
    expect((store.getPath('state.relay.pending') as unknown[]).length).toBe(1);

    // Local writes work and are tagged with the client id.
    const change = client.setPath('settings.appearance.theme', 'light');
    expect(change.clientId).toBe(client.clientId);
    expect(store.getPath('settings.appearance.theme')).toBe('light');

    client.dispose();
  });
});

describe('IPC client live wire protocol', () => {
  it('applies preload batches, server events, and forwards client ops over /ws/state', async () => {
    const store = createStore();
    const fetchImpl = vi.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => ({ ok: true, result: { engine: {} } }),
    }));
    const client = new IpcClient(store, {
      fetchImpl: fetchImpl as unknown as typeof fetch,
      WebSocketImpl: FakeSocket as unknown as typeof WebSocket,
      probeTimeoutMs: 200,
    });
    await client.connect();
    expect(client.getStatus()).toBe('live');
    expect(fetchImpl).toHaveBeenCalled();
    expect(FakeSocket.instances).toHaveLength(1);
    const socket = FakeSocket.instances[0];
    expect(socket.url).toContain('/ws/state');

    socket.open();
    socket.serverSend({
      event: 'preload_batch',
      ops: [
        { op: 'set', path: 'state.engine', value: { status: 'idle', dry_run: true, kill_switch: false }, id: 1 },
        { op: 'set', path: 'state.logs', value: [], id: 2 },
        { op: 'set', path: 'settings.appearance.theme', value: 'dark', id: 3 },
      ],
      counter: 3,
    });
    expect(store.getPath('state.engine.dry_run')).toBe(true);
    expect(store.counter).toBe(3);
    expect(socket.sent.map((raw) => JSON.parse(raw))).toContainEqual({ op: 'ack_preload' });

    // Local mutation -> append_client; echo with the same client id is ignored.
    const change = client.appendPath('state.logs', { msg: 'local' });
    const forwarded = socket.sent.map((raw) => JSON.parse(raw)).find((msg) => msg.op === 'append_client');
    expect(forwarded).toMatchObject({
      op: 'append_client',
      path: 'state.logs',
      id: change.id,
      client_id: client.clientId,
    });
    socket.serverSend({
      event: 'append',
      path: 'state.logs',
      value: { msg: 'local' },
      id: change.id,
      client_id: client.clientId,
    });
    expect((store.getPath('state.logs') as unknown[]).length).toBe(1);

    // Remote op from another client applies.
    socket.serverSend({
      event: 'set',
      path: 'settings.appearance.theme',
      value: 'light',
      id: 10,
      client_id: 'other-client',
    });
    expect(store.getPath('settings.appearance.theme')).toBe('light');

    // engine_state, remote_session, and log events.
    socket.serverSend({ event: 'engine_state', state: 'running', dry_run: true, kill_switch: false });
    expect(store.getPath('state.engine.status')).toBe('running');
    socket.serverSend({ event: 'remote_session', active: true, permission: 'view', guest: 'MapleScout' });
    expect(store.getPath('state.remote_session')).toMatchObject({
      active: true,
      permission: 'view',
      guest: 'MapleScout',
    });
    socket.serverSend({ event: 'log', level: 'warn', message: 'remote log line', ts: '2026-12-28T00:00:00.000Z' });
    const logs = store.getPath('state.logs') as { message: string }[];
    expect(logs.at(-1)?.message).toBe('remote log line');

    socket.serverSend({ event: 'counter_resync', counter: 99 });
    expect(store.counter).toBe(99);

    // Rollback event restores a value.
    socket.serverSend({ event: 'rollback', path: 'settings.appearance.theme', value: 'dark', id: 100 });
    expect(store.getPath('settings.appearance.theme')).toBe('dark');

    // RPC goes over POST /api/rpc when live.
    fetchImpl.mockClear();
    await client.rpc('Control', 'Status');
    expect(fetchImpl).toHaveBeenCalledTimes(1);
    const [url, init] = fetchImpl.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toContain('/api/rpc');
    expect(init.method).toBe('POST');
    expect(JSON.parse(String(init.body))).toEqual({ namespace: 'Control', method: 'Status', params: {} });

    client.dispose();
  });

  it('falls back to offline preview when the loopback probe fails', async () => {
    const store = createStore();
    const fetchImpl = vi.fn(async () => {
      throw new Error('connection refused');
    });
    const client = new IpcClient(store, {
      fetchImpl: fetchImpl as unknown as typeof fetch,
      WebSocketImpl: FakeSocket as unknown as typeof WebSocket,
      probeTimeoutMs: 100,
    });
    await client.connect();
    expect(client.getStatus()).toBe('offline');
    expect(store.getPath('settings.capture.dryRun')).toBe(true);
    client.dispose();
  });
});
