import { describe, expect, it } from 'vitest';
import {
  PathError,
  ROOT_NAMES,
  createStore,
  parsePath,
  pathMatches,
  subscriptionPatternsFor,
  type PathChange,
  type PathOp,
} from '../lib/store';

describe('store path grammar', () => {
  it('exposes the seven canonical roots as empty objects', () => {
    expect(ROOT_NAMES).toEqual([
      'settings',
      'state',
      'accounts',
      'planters',
      'statistics',
      'analytics',
      'pathtest',
    ]);
    const store = createStore();
    for (const root of ROOT_NAMES) {
      expect(store.snapshotRoot(root)).toEqual({});
    }
    expect(Object.keys(store.snapshotAll())).toHaveLength(7);
  });

  it('parses dot, bracket key, quoted key, index, wildcard and globstar forms', () => {
    expect(parsePath('settings.presets[Default].gather.ai.hive_color')).toEqual([
      { kind: 'field', name: 'settings' },
      { kind: 'field', name: 'presets' },
      { kind: 'key', name: 'Default' },
      { kind: 'field', name: 'gather' },
      { kind: 'field', name: 'ai' },
      { kind: 'field', name: 'hive_color' },
    ]);
    expect(parsePath('accounts.accounts[0].preset')).toEqual([
      { kind: 'field', name: 'accounts' },
      { kind: 'field', name: 'accounts' },
      { kind: 'index', index: 0 },
      { kind: 'field', name: 'preset' },
    ]);
    expect(parsePath('state.macros[acc1].networking.**')).toEqual([
      { kind: 'field', name: 'state' },
      { kind: 'field', name: 'macros' },
      { kind: 'key', name: 'acc1' },
      { kind: 'field', name: 'networking' },
      { kind: 'globstar' },
    ]);
    expect(parsePath('settings.presets[*].discord.pings.*UserID')).toEqual([
      { kind: 'field', name: 'settings' },
      { kind: 'field', name: 'presets' },
      { kind: 'wildcard' },
      { kind: 'field', name: 'discord' },
      { kind: 'field', name: 'pings' },
      { kind: 'field', name: '*UserID' },
    ]);
    expect(parsePath("settings.presets['My Preset'].join")).toEqual([
      { kind: 'field', name: 'settings' },
      { kind: 'field', name: 'presets' },
      { kind: 'key', name: 'My Preset' },
      { kind: 'field', name: 'join' },
    ]);
    expect(parsePath('accounts.accounts[0][1]').slice(-2)).toEqual([
      { kind: 'index', index: 0 },
      { kind: 'index', index: 1 },
    ]);
  });

  it('rejects malformed paths', () => {
    const bad = [
      '',
      ' settings.x',
      'settings.x ',
      '.',
      'settings..x',
      'settings.x.',
      'settings.x[',
      'settings.x[]',
      'settings.x[abc',
      'settings.x[0]trailing',
      'settings.x[-1]',
      'settings.x[1.5]',
      "settings.x['unterminated]",
      "settings.x['a']b",
      'settings.x[0',
      'settings[0]x',
      'unknown_root.x',
      '[settings].x',
      'settings.x[99999999999999999999999999999999999999]',
      `settings${'.a'.repeat(65)}`,
    ];
    for (const path of bad) {
      expect(() => parsePath(path), path).toThrow(PathError);
    }
  });

  it('matches wildcard patterns including field/key equivalence and globstar zero-or-more', () => {
    expect(pathMatches('state.macros[*].networking.**', 'state.macros[a].networking')).toBe(true);
    expect(pathMatches('state.macros[*].networking.**', 'state.macros[a].networking.x.y')).toBe(true);
    expect(pathMatches('state.macros[*].networking.**', 'state.macros[a].other')).toBe(false);
    expect(pathMatches('settings.presets.Default.gather', 'settings.presets[Default].gather')).toBe(true);
    expect(pathMatches('state.*', 'state.a.b')).toBe(false);
    expect(pathMatches('state.**', 'state.a.b.c')).toBe(true);
    expect(pathMatches('state.a', 'state.a.b')).toBe(false);
    expect(pathMatches('accounts.accounts[0].preset', 'accounts.accounts[0].preset')).toBe(true);
    expect(pathMatches('accounts.accounts[0].preset', 'accounts.accounts[1].preset')).toBe(false);
  });

  it('computes subscription patterns for descendants and ancestors', () => {
    const patterns = subscriptionPatternsFor("settings.profiles['Blue Eco'].base_token_weights.pop_star");
    expect(patterns).toContain('settings');
    expect(patterns).toContain('settings.profiles');
    expect(patterns).toContain("settings.profiles['Blue Eco']");
    expect(patterns).toContain("settings.profiles['Blue Eco'].base_token_weights.pop_star.**");
  });
});

describe('store mutations', () => {
  it('sets, reads, creates nested objects, and returns change metadata', () => {
    const store = createStore();
    const change = store.setPath('settings.presets[Default].gather.ai.hive_color', 'blue');
    expect(change.op).toBe('set');
    expect(change.previous).toBeUndefined();
    expect(change.value).toBe('blue');
    expect(change.id).toBe(1);
    expect(store.counter).toBe(1);
    expect(store.getPath('settings.presets[Default].gather.ai.hive_color')).toBe('blue');
    expect(store.getPath('settings.presets[Default]')).toEqual({
      gather: { ai: { hive_color: 'blue' } },
    });
    expect(store.getPath('not a path')).toBeUndefined();
    expect(store.getPath('settings.*.bad')).toBeUndefined();
  });

  it('appends to arrays, inserts at indices, shifts on delete, and updates immutably', () => {
    const store = createStore();
    const before = store.getPath('accounts');
    store.appendPath('accounts.accounts', { name: 'Main', preset: 'Default' });
    store.appendPath('accounts.accounts', { name: 'Alt', preset: 'Blue' });
    expect(store.getPath('accounts.accounts[1].name')).toBe('Alt');
    const indexed = store.setPath('accounts.accounts[0].preset', 'Mixed');
    expect(indexed.previous).toBe('Default');
    expect(store.getPath('accounts.accounts[0].preset')).toBe('Mixed');
    // The old root snapshot must not be mutated in place.
    expect(before).toEqual({});

    const deleted = store.deletePath('accounts.accounts[0]');
    expect(deleted.previous).toEqual({ name: 'Main', preset: 'Mixed' });
    expect(store.getPath('accounts.accounts[0].name')).toBe('Alt');
    expect(store.getPath('accounts.accounts[1]')).toBeUndefined();
  });

  it('rejects wildcard, out-of-bounds, non-array append, and missing deletions', () => {
    const store = createStore();
    expect(() => store.setPath('settings.*.bad', 1)).toThrow(PathError);
    store.appendPath('accounts.accounts', { name: 'Main' });
    expect(() => store.setPath('accounts.accounts[9].preset', 'x')).toThrow(/out of bounds/);
    store.setPath('settings.capture', { backend: 'auto' });
    expect(() => store.appendPath('settings.capture', 1)).toThrow(/not an array/);
    expect(() => store.deletePath('accounts.accounts[10]')).toThrow(/path not found/);
    expect(() => store.deletePath('settings.capture.does_not_exist')).toThrow(/path not found/);
  });

  it('replaces a root with withRoot and records a preload op', () => {
    const store = createStore();
    expect(() => store.withRoot('unknown', {})).toThrow(PathError);
    store.withRoot('pathtest', { routes: [] });
    expect(store.snapshotRoot('pathtest')).toEqual({ routes: [] });
    const ops = store.preloadOps();
    expect(ops).toHaveLength(1);
    expect(ops[0]).toMatchObject({ op: 'set', path: 'pathtest', id: 1 });
  });

  it('copies values on write so caller mutations cannot corrupt the store', () => {
    const store = createStore();
    const payload = { rooms: ['a'] };
    store.setPath('pathtest.data', payload);
    payload.rooms.push('mutated');
    expect(store.getPath('pathtest.data')).toEqual({ rooms: ['a'] });
  });
});

describe('store subscriptions & rollback', () => {
  it('dispatches exact, single-wildcard, and globstar listeners in registration order', () => {
    const store = createStore();
    const events: { label: string; path: string; op: string }[] = [];
    const exact = store.subscribe('settings.capture.dry_run', (change) => {
      events.push({ label: 'exact', path: change.path, op: change.op });
    });
    store.subscribe('settings.presets[*].gather.ai.hive_color', (change) => {
      events.push({ label: 'single', path: change.path, op: change.op });
    });
    store.subscribe('state.macros[acc1].networking.**', (change) => {
      events.push({ label: 'glob', path: change.path, op: change.op });
    });
    store.subscribe('state.macros.*.status', (change) => {
      events.push({ label: 'any_status', path: change.path, op: change.op });
    });

    store.setPath('settings.capture.dry_run', false);
    store.setPath('settings.presets[Default].gather.ai.hive_color', 'red');
    store.setPath('settings.presets[Blue].gather.ai.hive_color', 'blue');
    store.setPath('state.macros[acc1].networking.unused.key', 1);
    store.setPath('state.macros[acc1].networking', { role: 'main' });
    store.setPath('state.macros[acc1].status', 'gathering');
    store.setPath('state.macros[acc2].status', 'idle');
    store.setPath('state.macros[acc1].networking.other', true);
    store.appendPath('state.macros[acc1].networking.savedRelays', { name: 'r' });

    expect(events.map((event) => event.label)).toEqual([
      'exact',
      'single',
      'single',
      'glob',
      'glob',
      'any_status',
      'any_status',
      'glob',
      'glob',
    ]);
    expect(events[8].op).toBe('append');
    expect(store.unsubscribe(exact)).toBe(true);
    expect(store.unsubscribe(exact)).toBe(false);
    store.setPath('settings.capture.dry_run', true);
    expect(events).toHaveLength(9);
  });

  it('rejects malformed subscription patterns', () => {
    const store = createStore();
    expect(() => store.subscribe('bad..path', () => {})).toThrow(PathError);
    expect(() => store.subscribe('nope.x', () => {})).toThrow(PathError);
  });

  it('rolls back sets, appends, and deletes while recording rollback ops', () => {
    const store = createStore();
    store.setPath('state.config.activeAccount', 'Main');
    const change = store.setPath('state.config.activeAccount', 'Alt');
    expect(change.previous).toBe('Main');
    store.rollback(change);
    expect(store.getPath('state.config.activeAccount')).toBe('Main');
    expect(store.counter).toBe(3);
    expect(store.preloadOps().at(-1)?.op).toBe('rollback');

    const created = store.setPath('state.foo.bar', 5);
    store.rollback(created);
    expect(store.getPath('state.foo.bar')).toBeUndefined();

    const appended = store.appendPath('statistics.sessions', { id: 1 });
    store.appendPath('statistics.sessions', { id: 2 });
    store.rollback(appended);
    expect(store.getPath('statistics.sessions')).toBeUndefined();

    const createdArray = store.setPath('statistics.sessions', []);
    store.appendPath('statistics.sessions', { id: 1 });
    store.rollback(createdArray);
    expect(store.getPath('statistics.sessions')).toBeUndefined();

    const deletion = store.deletePath('state.config.activeAccount');
    expect(store.getPath('state.config.activeAccount')).toBeUndefined();
    store.rollback(deletion);
    expect(store.getPath('state.config.activeAccount')).toBe('Main');
  });
});

describe('store preload batches & snapshots', () => {
  it('applies set, append, delete, and rollback ops and advances the counter', () => {
    const store = createStore();
    const ops: PathOp[] = [
      { op: 'set', path: 'settings.capture.dry_run', value: true, id: 1 },
      { op: 'set', path: 'state.logs', value: [], id: 2 },
      { op: 'append', path: 'state.logs', value: { msg: 'one' }, id: 3 },
      { op: 'append', path: 'state.logs', value: { msg: 'two' }, id: 4 },
      { op: 'delete', path: 'state.logs[0]', id: 5 },
      { op: 'set', path: 'pathtest.temp', value: 'x', id: 6 },
      { op: 'rollback', path: 'pathtest.temp', id: 7 },
    ];
    const result = store.applyPreloadBatch(ops, 7);
    expect(result).toEqual({ applied: 7, skipped: 0 });
    expect(store.getPath('settings.capture.dry_run')).toBe(true);
    expect(store.getPath('state.logs')).toEqual([{ msg: 'two' }]);
    expect(store.getPath('pathtest.temp')).toBeUndefined();
    expect(store.counter).toBe(7);
  });

  it('skips malformed ops without aborting the batch', () => {
    const store = createStore();
    const result = store.applyPreloadBatch([
      { op: 'set', path: 'not a root', value: 1, id: 1 },
      { op: 'append', path: 'state.items', value: 'a', id: 2 },
      { op: 'append', path: 'state.items', value: 'b', id: 3 },
      { op: 'append', path: 'state.items.deep', value: 'c', id: 4 },
      { op: 'set', path: 'state.flag', value: false, id: 5 },
    ]);
    expect(result.skipped).toBe(2);
    expect(result.applied).toBe(3);
    expect(store.getPath('state.items')).toEqual(['a', 'b']);
    expect(store.getPath('state.flag')).toBe(false);
  });

  it('applies runtime snapshots by replacing all roots and notifying subscribers', () => {
    const store = createStore();
    store.setPath('state.old', 'value');
    let notifications = 0;
    store.subscribe('settings.gather.**', () => {
      notifications += 1;
    });
    store.applyRuntimeSnapshot({ settings: { gather: { field: 'clover' } }, state: { engine: {} } }, 42);
    expect(store.getPath('settings.gather.field')).toBe('clover');
    expect(store.getPath('state.old')).toBeUndefined();
    expect(store.getPath('planters')).toEqual({});
    expect(store.counter).toBe(42);
    expect(notifications).toBeGreaterThan(0);
  });

  it('accepts client-tagged changes and returns cloned values', () => {
    const store = createStore();
    const change: PathChange = store.setPath('state.window', 'main', 'ui-abc');
    expect(change.clientId).toBe('ui-abc');
    expect(store.preloadOps().at(-1)).toMatchObject({ client_id: 'ui-abc', path: 'state.window' });
  });
});
