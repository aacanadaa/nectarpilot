// Reactive path-addressed JSON store for the NectarPilot UI.
// Mirrors nectarpilot-core::store: dot/bracket path grammar, 7 canonical
// roots, immutable updates (so React snapshots stay referentially stable),
// wildcard subscriptions (`*` and `**`), rollback, and preload batches.

import {
  createContext,
  createElement,
  useContext,
  useMemo,
  useRef,
  useSyncExternalStore,
  type ReactNode,
} from 'react';

export const ROOT_NAMES = [
  'settings',
  'state',
  'accounts',
  'planters',
  'statistics',
  'analytics',
  'pathtest',
] as const;

export type RootName = (typeof ROOT_NAMES)[number];

export const MAX_PATH_SEGMENTS = 64;

export class PathError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'PathError';
  }
}

export type PathSegment =
  | { kind: 'field'; name: string }
  | { kind: 'key'; name: string }
  | { kind: 'index'; index: number }
  | { kind: 'wildcard' }
  | { kind: 'globstar' };

export type PathOpKind = 'set' | 'append' | 'delete' | 'rollback';

/** Wire/audit operation (safe to serialize to the UI). */
export interface PathOp {
  op: PathOpKind;
  path: string;
  value?: unknown;
  id?: number;
  client_id?: string;
  clientId?: string;
}

/** Result of a store mutation; `previous` holds the value before the op. */
export interface PathChange {
  path: string;
  op: PathOpKind;
  value: unknown;
  previous: unknown;
  id: number;
  clientId?: string;
}

export type SubscriptionCallback = (change: PathChange) => void;

interface Subscription {
  pattern: PathSegment[];
  callback: SubscriptionCallback;
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

export function cloneValue<T>(value: T): T {
  if (value === null || typeof value !== 'object') return value;
  if (typeof structuredClone === 'function') {
    try {
      return structuredClone(value);
    } catch {
      // Fall through to JSON cloning for values structuredClone rejects.
    }
  }
  return JSON.parse(JSON.stringify(value)) as T;
}

function parseFieldToken(path: string, start: number): [PathSegment, number] {
  let end = start;
  while (end < path.length && path[end] !== '.' && path[end] !== '[') end += 1;
  const token = path.slice(start, end);
  if (!token) throw new PathError(`empty path segment in: ${JSON.stringify(path)}`);
  for (const ch of token) {
    const code = ch.codePointAt(0) ?? 0;
    if (
      /\s/.test(ch) ||
      code < 0x20 ||
      code === 0x7f ||
      ch === '[' ||
      ch === ']' ||
      ch === '"' ||
      ch === "'" ||
      ch === '\\' ||
      ch === ',' ||
      ch === '{' ||
      ch === '}'
    ) {
      throw new PathError(`invalid character ${JSON.stringify(ch)} in path segment ${JSON.stringify(token)}`);
    }
  }
  if (token === '*') return [{ kind: 'wildcard' }, end];
  if (token === '**') return [{ kind: 'globstar' }, end];
  return [{ kind: 'field', name: token }, end];
}

function parseBracketToken(path: string, start: number): [PathSegment, number] {
  let pos = start + 1;
  if (pos >= path.length) throw new PathError(`unclosed '[' in path: ${JSON.stringify(path)}`);
  if (path[pos] === ']') throw new PathError(`empty bracket segment in path: ${JSON.stringify(path)}`);

  if (path[pos] === "'" || path[pos] === '"') {
    const quote = path[pos];
    pos += 1;
    let key = '';
    let closed = false;
    while (pos < path.length) {
      const ch = path[pos];
      if (ch === '\\') {
        pos += 1;
        if (pos >= path.length) {
          throw new PathError(`unterminated escape in path: ${JSON.stringify(path)}`);
        }
        const escaped = path[pos];
        if (escaped === 'n') key += '\n';
        else if (escaped === 't') key += '\t';
        else key += escaped;
        pos += 1;
        continue;
      }
      if (ch === quote) {
        pos += 1;
        closed = true;
        break;
      }
      const code = ch.codePointAt(0) ?? 0;
      if (code < 0x20 || code === 0x7f) {
        throw new PathError(`control character in bracket key: ${JSON.stringify(path)}`);
      }
      key += ch;
      pos += 1;
    }
    if (!closed) throw new PathError(`unterminated quoted bracket key in path: ${JSON.stringify(path)}`);
    if (pos >= path.length || path[pos] !== ']') {
      throw new PathError(`expected ']' after quoted bracket key in path: ${JSON.stringify(path)}`);
    }
    if (!key) throw new PathError(`empty bracket key in path: ${JSON.stringify(path)}`);
    return [{ kind: 'key', name: key }, pos + 1];
  }

  let end = pos;
  while (end < path.length && path[end] !== ']') {
    if (path[end] === '[') {
      throw new PathError(`nested '[' in bracket segment: ${JSON.stringify(path)}`);
    }
    end += 1;
  }
  if (end >= path.length) throw new PathError(`unclosed '[' in path: ${JSON.stringify(path)}`);
  const content = path.slice(pos, end);
  if (!content) throw new PathError(`empty bracket segment in path: ${JSON.stringify(path)}`);
  for (const ch of content) {
    if (/\s/.test(ch) || ch.codePointAt(0)! < 0x20 || ch.codePointAt(0) === 0x7f) {
      throw new PathError(`whitespace is not allowed in bracket segment ${JSON.stringify(content)}`);
    }
  }
  if (content === '*') return [{ kind: 'wildcard' }, end + 1];
  if (content === '**') return [{ kind: 'globstar' }, end + 1];
  if (content.startsWith('-') || content.startsWith('+')) {
    throw new PathError(`invalid numeric bracket index ${JSON.stringify(content)}`);
  }
  if (/^[0-9]+$/.test(content)) {
    const index = Number(content);
    if (!Number.isSafeInteger(index)) {
      throw new PathError(`array index out of range in bracket segment ${JSON.stringify(content)}`);
    }
    return [{ kind: 'index', index }, end + 1];
  }
  if (content.includes('.') || content.includes('"') || content.includes("'")) {
    throw new PathError(`invalid bare bracket key ${JSON.stringify(content)} (quote it)`);
  }
  return [{ kind: 'key', name: content }, end + 1];
}

/**
 * Parse a concrete or wildcard path into compiled segments.
 * Grammar: `settings.gather.ai.hive_color`, `settings.presets[Default].gather`,
 * `accounts.accounts[0].preset`, `settings.presets['My Preset']`, `*`, `**`.
 */
export function parsePath(path: string): PathSegment[] {
  if (typeof path !== 'string' || path.length === 0) {
    throw new PathError('path must not be empty');
  }
  if (path.trim() !== path) {
    throw new PathError(`path must not have leading or trailing whitespace: ${JSON.stringify(path)}`);
  }
  const segments: PathSegment[] = [];
  if (path[0] === '[' || path[0] === '.') {
    throw new PathError(`path must start with a root field name: ${JSON.stringify(path)}`);
  }
  const [first, next] = parseFieldToken(path, 0);
  segments.push(first);
  let index = next;

  while (index < path.length) {
    const ch = path[index];
    if (ch === '.') {
      index += 1;
      if (index >= path.length) throw new PathError(`trailing '.' in path: ${JSON.stringify(path)}`);
      if (path[index] === '.') throw new PathError(`empty path segment in: ${JSON.stringify(path)}`);
      if (path[index] === '[') {
        throw new PathError(`unexpected '[' after '.' in path: ${JSON.stringify(path)}`);
      }
      const [segment, nextIndex] = parseFieldToken(path, index);
      segments.push(segment);
      index = nextIndex;
    } else if (ch === '[') {
      const [segment, nextIndex] = parseBracketToken(path, index);
      segments.push(segment);
      index = nextIndex;
      if (index < path.length && path[index] !== '.' && path[index] !== '[') {
        throw new PathError(`unexpected trailing characters after ']' in path: ${JSON.stringify(path)}`);
      }
    } else {
      throw new PathError(`unexpected character in path: ${JSON.stringify(path)}`);
    }
  }

  if (segments.length > MAX_PATH_SEGMENTS) {
    throw new PathError(`path has too many segments (max ${MAX_PATH_SEGMENTS}): ${JSON.stringify(path)}`);
  }
  const head = segments[0];
  if (head.kind !== 'field' || !(ROOT_NAMES as readonly string[]).includes(head.name)) {
    const root = head.kind === 'field' ? head.name : String(head.kind);
    throw new PathError(`unknown config root ${JSON.stringify(root)}`);
  }
  return segments;
}

/** Reject patterns containing wildcard segments for mutation operations. */
export function ensureConcrete(segments: readonly PathSegment[]): void {
  if (segments.some((segment) => segment.kind === 'wildcard' || segment.kind === 'globstar')) {
    throw new PathError('path must not contain wildcards for this operation');
  }
}

export function segmentMatches(pattern: PathSegment, actual: PathSegment): boolean {
  switch (pattern.kind) {
    case 'wildcard':
    case 'globstar':
      return actual.kind !== 'wildcard' && actual.kind !== 'globstar';
    case 'field':
    case 'key':
      return (actual.kind === 'field' || actual.kind === 'key') && actual.name === pattern.name;
    case 'index':
      return actual.kind === 'index' && actual.index === pattern.index;
    default:
      return false;
  }
}

export function matchSegments(pattern: readonly PathSegment[], path: readonly PathSegment[]): boolean {
  if (pattern.length === 0) return path.length === 0;
  const [first, ...rest] = pattern;
  if (first.kind === 'globstar') {
    if (matchSegments(rest, path)) return true;
    if (path.length > 0) return matchSegments(pattern, path.slice(1));
    return false;
  }
  if (path.length === 0) return false;
  return segmentMatches(first, path[0]) && matchSegments(rest, path.slice(1));
}

/** Parse and match a pattern against a concrete path string. */
export function pathMatches(pattern: string, concretePath: string): boolean {
  const compiled = parsePath(pattern);
  const concrete = parsePath(concretePath);
  ensureConcrete(concrete);
  return matchSegments(compiled, concrete);
}

function resolveSegments(
  roots: Record<string, unknown>,
  segments: readonly PathSegment[],
): { found: boolean; value: unknown } {
  const head = segments[0];
  if (head.kind !== 'field') return { found: false, value: undefined };
  if (!Object.prototype.hasOwnProperty.call(roots, head.name)) {
    return { found: false, value: undefined };
  }
  let current: unknown = roots[head.name];
  for (let i = 1; i < segments.length; i += 1) {
    const segment = segments[i];
    if (segment.kind === 'field' || segment.kind === 'key') {
      if (!isPlainObject(current) || !Object.prototype.hasOwnProperty.call(current, segment.name)) {
        return { found: false, value: undefined };
      }
      current = current[segment.name];
    } else if (segment.kind === 'index') {
      if (!Array.isArray(current) || segment.index >= current.length) {
        return { found: false, value: undefined };
      }
      current = current[segment.index];
    } else {
      return { found: false, value: undefined };
    }
  }
  return { found: true, value: current };
}

function setIn(current: unknown, segments: readonly PathSegment[], value: unknown): unknown {
  if (segments.length === 0) return cloneValue(value);
  const [segment, ...rest] = segments;
  if (segment.kind === 'field' || segment.kind === 'key') {
    let object: Record<string, unknown>;
    if (current === null || current === undefined) {
      object = {};
    } else if (isPlainObject(current)) {
      object = { ...current };
    } else {
      throw new PathError(`cannot traverse field ${JSON.stringify(segment.name)}: value is not an object`);
    }
    if (rest.length === 0) {
      object[segment.name] = cloneValue(value);
      return object;
    }
    const hasKey = Object.prototype.hasOwnProperty.call(object, segment.name);
    const existing = hasKey ? object[segment.name] : undefined;
    if (existing === undefined || existing === null) {
      object[segment.name] = setIn({}, rest, value);
    } else {
      object[segment.name] = setIn(existing, rest, value);
    }
    return object;
  }
  if (segment.kind === 'index') {
    if (!Array.isArray(current)) throw new PathError('cannot index a non-array value');
    if (segment.index >= current.length) {
      throw new PathError(`array index ${segment.index} out of bounds (len ${current.length})`);
    }
    const copy = current.slice();
    copy[segment.index] = setIn(current[segment.index], rest, value);
    return copy;
  }
  throw new PathError('path must not contain wildcards for this operation');
}

function appendIn(current: unknown, segments: readonly PathSegment[], value: unknown): unknown {
  if (segments.length === 0) throw new PathError('cannot append without a target path');
  const [segment, ...rest] = segments;
  if (segment.kind === 'field' || segment.kind === 'key') {
    let object: Record<string, unknown>;
    if (current === null || current === undefined) {
      object = {};
    } else if (isPlainObject(current)) {
      object = { ...current };
    } else {
      throw new PathError(`cannot traverse field ${JSON.stringify(segment.name)}: value is not an object`);
    }
    if (rest.length === 0) {
      const exists = Object.prototype.hasOwnProperty.call(object, segment.name);
      const existing = exists ? object[segment.name] : undefined;
      if (!exists) {
        object[segment.name] = [cloneValue(value)];
      } else if (Array.isArray(existing)) {
        object[segment.name] = [...existing, cloneValue(value)];
      } else {
        throw new PathError(`append target ${JSON.stringify(segment.name)} is not an array`);
      }
      return object;
    }
    const hasKey = Object.prototype.hasOwnProperty.call(object, segment.name);
    const existing = hasKey ? object[segment.name] : undefined;
    if (existing === undefined || existing === null) {
      object[segment.name] = appendIn({}, rest, value);
    } else {
      object[segment.name] = appendIn(existing, rest, value);
    }
    return object;
  }
  if (segment.kind === 'index') {
    if (!Array.isArray(current)) throw new PathError('cannot index a non-array value');
    if (segment.index >= current.length) {
      throw new PathError(`array index ${segment.index} out of bounds (len ${current.length})`);
    }
    const copy = current.slice();
    copy[segment.index] = appendIn(current[segment.index], rest, value);
    return copy;
  }
  throw new PathError('path must not contain wildcards for this operation');
}

interface DeleteResult {
  next: unknown;
  removed: boolean;
  value: unknown;
}

function deleteIn(current: unknown, segments: readonly PathSegment[]): DeleteResult {
  if (segments.length === 0) throw new PathError('cannot delete an empty path');
  const [segment, ...rest] = segments;
  if (segment.kind === 'field' || segment.kind === 'key') {
    if (!isPlainObject(current)) return { next: current, removed: false, value: undefined };
    if (!Object.prototype.hasOwnProperty.call(current, segment.name)) {
      return { next: current, removed: false, value: undefined };
    }
    if (rest.length === 0) {
      const copy = { ...current };
      const value = copy[segment.name];
      delete copy[segment.name];
      return { next: copy, removed: true, value };
    }
    const child = deleteIn(current[segment.name], rest);
    if (!child.removed) return { next: current, removed: false, value: undefined };
    const copy = { ...current };
    copy[segment.name] = child.next;
    return { next: copy, removed: true, value: child.value };
  }
  if (segment.kind === 'index') {
    if (!Array.isArray(current)) return { next: current, removed: false, value: undefined };
    if (segment.index >= current.length) return { next: current, removed: false, value: undefined };
    if (rest.length === 0) {
      const copy = current.slice();
      const [value] = copy.splice(segment.index, 1);
      return { next: copy, removed: true, value };
    }
    const child = deleteIn(current[segment.index], rest);
    if (!child.removed) return { next: current, removed: false, value: undefined };
    const copy = current.slice();
    copy[segment.index] = child.next;
    return { next: copy, removed: true, value: child.value };
  }
  throw new PathError('path must not contain wildcards for this operation');
}

export interface PreloadResult {
  applied: number;
  skipped: number;
}

export class Store {
  private roots: Record<string, unknown>;
  private opCounter = 0;
  private nextSubscription = 0;
  private preload: PathOp[] = [];
  private subscriptions = new Map<number, Subscription>();

  constructor(initialRoots?: Record<string, unknown>) {
    this.roots = {};
    for (const root of ROOT_NAMES) this.roots[root] = {};
    if (initialRoots) {
      for (const root of ROOT_NAMES) {
        if (Object.prototype.hasOwnProperty.call(initialRoots, root)) {
          this.roots[root] = cloneValue(initialRoots[root]);
        }
      }
    }
  }

  /** Operation counter (also the id of the most recent mutation). */
  get counter(): number {
    return this.opCounter;
  }

  getCounter(): number {
    return this.opCounter;
  }

  /** All operations applied since the store was created (bounded log). */
  preloadOps(): PathOp[] {
    return this.preload.slice();
  }

  /** Read a concrete path. Returns undefined for missing or malformed paths. */
  getPath(path: string): unknown {
    let segments: PathSegment[];
    try {
      segments = parsePath(path);
      ensureConcrete(segments);
    } catch {
      return undefined;
    }
    const { found, value } = resolveSegments(this.roots, segments);
    return found ? value : undefined;
  }

  /** Snapshot one root namespace. */
  snapshotRoot(name: string): unknown {
    if (!(ROOT_NAMES as readonly string[]).includes(name)) return undefined;
    return this.roots[name];
  }

  /** Snapshot all root namespaces (shallow map of immutable roots). */
  snapshotAll(): Record<string, unknown> {
    return { ...this.roots };
  }

  /** Replace a root namespace, recording the operation in the preload log. */
  withRoot(name: string, value: unknown): PathChange {
    if (!(ROOT_NAMES as readonly string[]).includes(name)) {
      throw new PathError(`unknown config root ${JSON.stringify(name)}`);
    }
    const previous = this.roots[name];
    const cloned = cloneValue(value);
    this.roots = { ...this.roots, [name]: cloned };
    const id = this.nextId();
    const change: PathChange = {
      path: name,
      op: 'set',
      value: cloned,
      previous,
      id,
    };
    this.recordOp({ op: 'set', path: name, value: cloned, id });
    this.notify([{ kind: 'field', name }], change);
    return change;
  }

  setPath(path: string, value: unknown, clientId?: string): PathChange {
    const segments = parsePath(path);
    ensureConcrete(segments);
    const root = (segments[0] as { kind: 'field'; name: string }).name;
    const resolved = resolveSegments(this.roots, segments);
    const previous = resolved.found ? resolved.value : undefined;
    let nextRoot: unknown;
    if (segments.length === 1) {
      nextRoot = cloneValue(value);
    } else {
      const currentRoot = this.roots[root];
      nextRoot = setIn(currentRoot === undefined ? {} : currentRoot, segments.slice(1), value);
    }
    this.roots = { ...this.roots, [root]: nextRoot };
    const id = this.nextId();
    const stored = cloneValue(value);
    const change: PathChange = {
      path,
      op: 'set',
      value: stored,
      previous,
      id,
      ...(clientId !== undefined ? { clientId } : {}),
    };
    this.recordOp({ op: 'set', path, value: stored, id, ...(clientId ? { client_id: clientId } : {}) });
    this.notify(segments, change);
    return change;
  }

  appendPath(path: string, value: unknown, clientId?: string): PathChange {
    const segments = parsePath(path);
    ensureConcrete(segments);
    const root = (segments[0] as { kind: 'field'; name: string }).name;
    const resolved = resolveSegments(this.roots, segments);
    const previous = resolved.found ? resolved.value : undefined;
    let nextRoot: unknown;
    if (segments.length === 1) {
      const existing = this.roots[root];
      if (Array.isArray(existing)) {
        nextRoot = [...existing, cloneValue(value)];
      } else {
        throw new PathError(`append target ${JSON.stringify(path)} is not an array`);
      }
    } else {
      const currentRoot = this.roots[root];
      nextRoot = appendIn(currentRoot === undefined ? {} : currentRoot, segments.slice(1), value);
    }
    this.roots = { ...this.roots, [root]: nextRoot };
    const id = this.nextId();
    const stored = cloneValue(value);
    const change: PathChange = {
      path,
      op: 'append',
      value: stored,
      previous,
      id,
      ...(clientId !== undefined ? { clientId } : {}),
    };
    this.recordOp({ op: 'append', path, value: stored, id, ...(clientId ? { client_id: clientId } : {}) });
    this.notify(segments, change);
    return change;
  }

  deletePath(path: string, clientId?: string): PathChange {
    const segments = parsePath(path);
    ensureConcrete(segments);
    const root = (segments[0] as { kind: 'field'; name: string }).name;
    let removed = false;
    let previous: unknown;
    let nextRoot: unknown;
    if (segments.length === 1) {
      if (Object.prototype.hasOwnProperty.call(this.roots, root)) {
        previous = this.roots[root];
        const copy = { ...this.roots };
        delete copy[root];
        this.roots = copy;
        removed = true;
      }
    } else {
      const result = deleteIn(this.roots[root], segments.slice(1));
      if (result.removed) {
        removed = true;
        previous = result.value;
        nextRoot = result.next;
        this.roots = { ...this.roots, [root]: nextRoot };
      }
    }
    if (!removed) throw new PathError(`path not found: ${JSON.stringify(path)}`);
    const id = this.nextId();
    const change: PathChange = {
      path,
      op: 'delete',
      value: undefined,
      previous,
      id,
      ...(clientId !== undefined ? { clientId } : {}),
    };
    this.recordOp({ op: 'delete', path, id, ...(clientId ? { client_id: clientId } : {}) });
    this.notify(segments, change);
    return change;
  }

  /**
   * Restore the value at `change.path` to `change.previous` (or delete the
   * path when there was no previous value).
   */
  rollback(change: PathChange): PathChange {
    const segments = parsePath(change.path);
    ensureConcrete(segments);
    const root = (segments[0] as { kind: 'field'; name: string }).name;
    const resolvedCurrent = resolveSegments(this.roots, segments);
    const current = resolvedCurrent.found ? resolvedCurrent.value : undefined;
    const restored = change.previous;

    if (restored !== undefined) {
      if (segments.length === 1) {
        this.roots = { ...this.roots, [root]: cloneValue(restored) };
      } else {
        const currentRoot = this.roots[root] === undefined ? {} : this.roots[root];
        const nextRoot = setIn(currentRoot, segments.slice(1), restored);
        this.roots = { ...this.roots, [root]: nextRoot };
      }
    } else if (segments.length === 1) {
      const copy = { ...this.roots };
      delete copy[root];
      this.roots = copy;
    } else {
      const result = deleteIn(this.roots[root], segments.slice(1));
      if (result.removed) {
        this.roots = { ...this.roots, [root]: result.next };
      }
    }

    const id = this.nextId();
    const rollbackChange: PathChange = {
      path: change.path,
      op: 'rollback',
      value: restored === undefined ? undefined : cloneValue(restored),
      previous: current,
      id,
      ...(change.clientId !== undefined ? { clientId: change.clientId } : {}),
    };
    this.recordOp({
      op: 'rollback',
      path: change.path,
      ...(restored !== undefined ? { value: cloneValue(restored) } : {}),
      id,
      ...(change.clientId ? { client_id: change.clientId } : {}),
    });
    this.notify(segments, rollbackChange);
    return rollbackChange;
  }

  /**
   * Apply a server preload batch in order. Tolerant: malformed ops or ops that
   * cannot be applied are skipped and counted instead of aborting the batch.
   */
  applyPreloadBatch(ops: readonly PathOp[], counter?: number): PreloadResult {
    let applied = 0;
    let skipped = 0;
    for (const rawOp of ops) {
      if (!rawOp || typeof rawOp !== 'object' || typeof rawOp.path !== 'string') {
        skipped += 1;
        continue;
      }
      const op = rawOp.op;
      if (op !== 'set' && op !== 'append' && op !== 'delete' && op !== 'rollback') {
        skipped += 1;
        continue;
      }
      try {
        const segments = parsePath(rawOp.path);
        ensureConcrete(segments);
        const root = (segments[0] as { kind: 'field'; name: string }).name;
        const resolved = resolveSegments(this.roots, segments);
        const previous = resolved.found ? resolved.value : undefined;
        const clientId = rawOp.client_id ?? rawOp.clientId;
        let nextRoot: unknown;
        let value: unknown;
        let changeValue: unknown;
        let changePrevious: unknown = previous;

        if (op === 'set') {
          if (!Object.prototype.hasOwnProperty.call(rawOp, 'value')) {
            skipped += 1;
            continue;
          }
          value = rawOp.value;
          changeValue = cloneValue(value);
          if (segments.length === 1) nextRoot = cloneValue(value);
          else nextRoot = setIn(this.roots[root] === undefined ? {} : this.roots[root], segments.slice(1), value);
        } else if (op === 'append') {
          value = rawOp.value;
          changeValue = cloneValue(value);
          if (segments.length === 1) {
            const existing = this.roots[root];
            if (Array.isArray(existing)) nextRoot = [...existing, cloneValue(value)];
            else nextRoot = [cloneValue(value)];
          } else {
            const base = this.roots[root] === undefined ? {} : this.roots[root];
            nextRoot = appendIn(base, segments.slice(1), value);
          }
        } else if (op === 'delete') {
          if (segments.length === 1) {
            if (!Object.prototype.hasOwnProperty.call(this.roots, root)) {
              skipped += 1;
              continue;
            }
            const copy = { ...this.roots };
            delete copy[root];
            nextRoot = undefined;
            changePrevious = previous;
            this.roots = copy;
            const id = rawOp.id ?? this.nextId();
            if (rawOp.id !== undefined) this.opCounter = Math.max(this.opCounter, rawOp.id);
            else this.opCounter = id;
            const change: PathChange = {
              path: rawOp.path,
              op: 'delete',
              value: undefined,
              previous,
              id,
              ...(clientId ? { clientId } : {}),
            };
            this.notify(segments, change);
            applied += 1;
            continue;
          }
          const result = deleteIn(this.roots[root], segments.slice(1));
          if (!result.removed) {
            skipped += 1;
            continue;
          }
          nextRoot = result.next;
          changeValue = undefined;
          changePrevious = result.value;
        } else {
          // rollback op from server: restore `value` when present, else delete.
          const hasValue = Object.prototype.hasOwnProperty.call(rawOp, 'value') && rawOp.value !== undefined;
          if (hasValue) {
            value = rawOp.value;
            changeValue = cloneValue(value);
            if (segments.length === 1) nextRoot = cloneValue(value);
            else nextRoot = setIn(this.roots[root] === undefined ? {} : this.roots[root], segments.slice(1), value);
          } else {
            if (segments.length === 1) {
              if (!Object.prototype.hasOwnProperty.call(this.roots, root)) {
                skipped += 1;
                continue;
              }
              const copy = { ...this.roots };
              delete copy[root];
              this.roots = copy;
              const id = rawOp.id ?? this.nextId();
              if (rawOp.id !== undefined) this.opCounter = Math.max(this.opCounter, rawOp.id);
              else this.opCounter = id;
              const change: PathChange = {
                path: rawOp.path,
                op: 'rollback',
                value: undefined,
                previous,
                id,
                ...(clientId ? { clientId } : {}),
              };
              this.notify(segments, change);
              applied += 1;
              continue;
            }
            const result = deleteIn(this.roots[root], segments.slice(1));
            if (!result.removed) {
              skipped += 1;
              continue;
            }
            nextRoot = result.next;
            changeValue = undefined;
            changePrevious = result.value;
          }
        }

        if (op !== 'delete' || segments.length !== 1) {
          this.roots = { ...this.roots, [root]: nextRoot };
        }
        const id = rawOp.id ?? this.nextId();
        if (rawOp.id !== undefined) this.opCounter = Math.max(this.opCounter, rawOp.id);
        else this.opCounter = id;
        const change: PathChange = {
          path: rawOp.path,
          op,
          value: changeValue,
          previous: changePrevious,
          id,
          ...(clientId ? { clientId } : {}),
        };
        this.notify(segments, change);
        applied += 1;
      } catch {
        skipped += 1;
      }
    }
    if (typeof counter === 'number' && Number.isFinite(counter)) {
      this.opCounter = Math.max(this.opCounter, counter);
    }
    return { applied, skipped };
  }

  /** Replace all roots from `runtime_snapshot` and notify every subscriber. */
  applyRuntimeSnapshot(roots: Record<string, unknown>, counter?: number): void {
    const previousRoots = this.roots;
    const next: Record<string, unknown> = {};
    for (const root of ROOT_NAMES) {
      next[root] = roots && Object.prototype.hasOwnProperty.call(roots, root) ? cloneValue(roots[root]) : {};
    }
    this.roots = next;
    if (typeof counter === 'number' && Number.isFinite(counter)) {
      this.opCounter = Math.max(this.opCounter, counter);
    }
    const id = this.opCounter;
    for (const subscription of Array.from(this.subscriptions.values())) {
      try {
        subscription.callback({
          path: '',
          op: 'set',
          value: undefined,
          previous: previousRoots,
          id,
        });
      } catch (error) {
        console.error('NectarPilot store subscriber failed', error);
      }
    }
  }

  /** Reset all roots to empty objects (or the given partial roots). */
  resetRoots(roots?: Record<string, unknown>, notify = true): void {
    if (roots) {
      this.applyRuntimeSnapshot(roots);
      return;
    }
    const previousRoots = this.roots;
    const empty: Record<string, unknown> = {};
    for (const root of ROOT_NAMES) empty[root] = {};
    this.roots = empty;
    if (notify) {
      for (const subscription of Array.from(this.subscriptions.values())) {
        try {
          subscription.callback({
            path: '',
            op: 'set',
            value: undefined,
            previous: previousRoots,
            id: this.opCounter,
          });
        } catch (error) {
          console.error('NectarPilot store subscriber failed', error);
        }
      }
    }
  }

  /** Override the operation counter (e.g. after a `counter_resync`). */
  setCounter(counter: number): void {
    if (Number.isFinite(counter)) this.opCounter = Math.max(0, Math.floor(counter));
  }

  /** Subscribe to a concrete path or `*` / `**` wildcard pattern. */
  subscribe(pattern: string, callback: SubscriptionCallback): number {
    const compiled = parsePath(pattern);
    this.nextSubscription += 1;
    const id = this.nextSubscription;
    this.subscriptions.set(id, { pattern: compiled, callback });
    return id;
  }

  unsubscribe(id: number): boolean {
    return this.subscriptions.delete(id);
  }

  private nextId(): number {
    this.opCounter += 1;
    return this.opCounter;
  }

  private recordOp(op: PathOp): void {
    this.preload.push(op);
    if (this.preload.length > 4096) this.preload.splice(0, this.preload.length - 4096);
  }

  private notify(segments: readonly PathSegment[], change: PathChange): void {
    for (const subscription of Array.from(this.subscriptions.values())) {
      if (matchSegments(subscription.pattern, segments)) {
        try {
          subscription.callback(change);
        } catch (error) {
          console.error('NectarPilot store subscriber failed', error);
        }
      }
    }
  }
}

export function createStore(initialRoots?: Record<string, unknown>): Store {
  return new Store(initialRoots);
}

// ---------------------------------------------------------------------------
// React bindings
// ---------------------------------------------------------------------------

const StoreContext = createContext<Store | null>(null);

export function StoreProvider({ store, children }: { store: Store; children?: ReactNode }) {
  return createElement(StoreContext.Provider, { value: store }, children);
}

export function useStore(): Store {
  const store = useContext(StoreContext);
  if (!store) throw new Error('useStore must be used inside <StoreProvider>');
  return store;
}

function quoteKey(key: string): string {
  const escaped = key
    .replace(/\\/g, '\\\\')
    .replace(/'/g, "\\'")
    .replace(/\n/g, '\\n')
    .replace(/\t/g, '\\t');
  return `['${escaped}']`;
}

function formatSegments(segments: readonly PathSegment[]): string {
  let out = '';
  segments.forEach((segment, index) => {
    if (segment.kind === 'field') {
      out += index === 0 ? segment.name : `.${segment.name}`;
    } else if (segment.kind === 'key') {
      out += quoteKey(segment.name);
    } else if (segment.kind === 'index') {
      out += `[${segment.index}]`;
    } else if (segment.kind === 'wildcard') {
      out += index === 0 ? '*' : '.';
      if (index !== 0) out += '*';
    } else if (segment.kind === 'globstar') {
      out += index === 0 ? '**' : '.**';
    }
  });
  return out;
}

/** Patterns that observe a path, its ancestors, and its descendants. */
export function subscriptionPatternsFor(path: string): string[] {
  let segments: PathSegment[];
  try {
    segments = parsePath(path);
  } catch {
    return [];
  }
  const hasWildcard = segments.some((s) => s.kind === 'wildcard' || s.kind === 'globstar');
  if (hasWildcard) return [path];
  const patterns = new Set<string>();
  for (let i = 1; i <= segments.length; i += 1) {
    patterns.add(formatSegments(segments.slice(0, i)));
  }
  patterns.add(`${formatSegments(segments)}.**`);
  return Array.from(patterns);
}

export function usePathValue<T>(path: string, fallback: T): T {
  const store = useStore();
  const patterns = useMemo(() => subscriptionPatternsFor(path), [path]);
  const subscribe = useMemo(
    () => (onStoreChange: () => void) => {
      const ids: number[] = [];
      for (const pattern of patterns) {
        try {
          ids.push(store.subscribe(pattern, onStoreChange));
        } catch {
          // Invalid path: no subscription.
        }
      }
      return () => {
        for (const id of ids) store.unsubscribe(id);
      };
    },
    [store, patterns],
  );
  const cacheRef = useRef<{ store: Store; path: string; raw: unknown; value: T } | null>(null);
  const fallbackRef = useRef<T>(fallback);
  fallbackRef.current = fallback;

  const getSnapshot = (): T => {
    const raw = store.getPath(path);
    const cache = cacheRef.current;
    if (cache && cache.store === store && cache.path === path && Object.is(cache.raw, raw)) {
      return cache.value;
    }
    const value = (raw === undefined ? fallbackRef.current : raw) as T;
    cacheRef.current = { store, path, raw, value };
    return value;
  };

  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}

export function useStoreRoot<T = unknown>(root: RootName): T {
  return usePathValue<T>(root, {} as T);
}
