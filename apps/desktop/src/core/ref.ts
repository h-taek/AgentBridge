// 기기가 붙은 경로와 id(spec/03 14.1절). 화면은 워크스페이스 · 파일을 글자 하나로 가리킨다. 이 기기 것은 지금처럼 절대 경로이고, 원격 것은
// 앞에 기기를 붙인다: 경로 `ssh://<호스트>/Users/…`, 워크스페이스 · 커널 id `ssh://<호스트>:<id>`.
//
// core와 백엔드는 기기를 모른다. 나갈 때 떼어(unwrap) 어느 기기로 보낼지 정하고, 들어올 때 붙인다(wrap). 그 경계가 client.ts와 invoke.ts다.
// 그래서 화면의 나머지는 이 글자를 뜻을 모르는 채 다뤄도 두 기기의 같은 경로가 섞이지 않는다. 경로를 사람이나 에이전트에게 보일 때만 `pathOf`를 쓴다.
import { path as paths } from '@ergane/ui/platform';

/** SSH 설정의 Host 이름. 이 기기는 빈 글자다. */
export type Device = string;
export const LOCAL: Device = '';

const REF = /^ssh:\/\/([^/:]+)(:?)([\s\S]*)$/;

export function refOf(device: Device, path: string): string {
  const p = paths.read(path);
  return device === LOCAL ? p : `ssh://${encodeURIComponent(device)}${p.startsWith('/') ? p : `/${p}`}`;
}

export function idOf(device: Device, id: string): string {
  return device === LOCAL ? id : `ssh://${encodeURIComponent(device)}:${id}`;
}

/** 기기와, 기기를 뗀 경로(또는 id). */
export function splitRef(ref: string): { device: Device; path: string } {
  const m = REF.exec(ref);
  if (!m) return { device: LOCAL, path: ref };
  const [, host, idSeparator, value] = m;
  const path = !idSeparator && /^\/[A-Za-z]:\//.test(value) ? value.slice(1) : value;
  return { device: decodeURIComponent(host), path: path || '/' };
}

export const deviceOf = (ref: string | null | undefined): Device => (ref ? splitRef(ref).device : LOCAL);
/** 그 기기 안의 경로. 화면에 보이거나 에이전트에 넘길 때 쓴다. */
export const pathOf = (ref: string): string => splitRef(ref).path;

/** 저장된 창이나 운영체제에서 받은 경로를 화면이 쓰는 모양으로 읽는다. */
export function readRef(ref: string): string {
  const { device, path } = splitRef(ref);
  return refOf(device, path);
}

export const nameOf = (ref: string): string => paths.name(pathOf(ref));
export const joinRef = (ref: string, ...names: string[]): string => refOf(deviceOf(ref), paths.join(pathOf(ref), ...names));

export function parentRef(ref: string): string | null {
  const { device, path } = splitRef(ref);
  const parent = paths.parent(path);
  return parent === null ? null : refOf(device, parent);
}

export function pathKey(ref: string): string {
  const { device, path } = splitRef(ref);
  const key = paths.comparisonKey(paths.read(path));
  return device === LOCAL ? key : `ssh://${encodeURIComponent(device)}${key.startsWith('/') ? key : `/${key}`}`;
}

export const samePath = (a: string, b: string): boolean => pathKey(a) === pathKey(b);

/** 폴더 자신도 포함한다. */
export const containsPath = (dir: string, file: string): boolean =>
  deviceOf(dir) === deviceOf(file) && (paths.equal(pathOf(dir), pathOf(file)) || paths.isUnder(pathOf(dir), pathOf(file)));

/** 같은 기기의 폴더 아래에 없으면 절대 경로를 돌려준다. */
export const relativeTo = (dir: string, file: string): string =>
  deviceOf(dir) === deviceOf(file) ? paths.relative(pathOf(dir), pathOf(file)) : pathOf(file);

export const displayPath = (ref: string, text = pathOf(ref)): string => paths.show(text, paths.isWindows(pathOf(ref)) ? 'windows' : 'macos');

/** 기기마다 묶는다. 처음 나온 순서다. */
export function byDevice<T>(list: readonly T[], of: (x: T) => Device): [Device, T[]][] {
  const out = new Map<Device, T[]>();
  for (const x of list) out.set(of(x), [...(out.get(of(x)) ?? []), x]);
  return [...out];
}

const ID_KEYS: ReadonlySet<string> = new Set(['workspaceId', 'workspaceIds']);
const PATH_KEYS: ReadonlySet<string> = new Set([
  ...['path', 'paths', 'workspacePath', 'workspaces', 'cwd', 'dir', 'from', 'to', 'root', 'roots', 'file', 'sources', 'scratchpadPath', 'worktree', 'itemPaths', 'layoutPath'],
]);

type Json = unknown;

function walk(v: Json, key: string, text: (s: string, key: string) => string): Json {
  if (typeof v === 'string') return text(v, key);
  if (Array.isArray(v)) return v.map((x) => walk(x, key, text));
  if (typeof v !== 'object' || v === null) return v;
  return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, walk(x, k, text)]));
}

/** 원격에서 온 값의 경로와 id에 기기를 붙인다. `key`: 값 자체가 글자일 때의 뜻. 만난 세션 id를 알려 준다. */
export function wrapIn<T>(device: Device, v: T, key = '', session?: (id: string) => void): T {
  if (device === LOCAL) return v;
  return walk(v, key, (s, k) => {
    if (k === 'sessionId') session?.(s);
    if (ID_KEYS.has(k)) return idOf(device, s);
    // 상대 경로(git의 파일 이름 등)는 그대로 둔다.
    return PATH_KEYS.has(k) && paths.isAbsolute(s) ? refOf(device, s) : s;
  }) as T;
}

/** 보낼 값에서 기기를 떼고, 어느 기기 것이었는지 돌려준다. 이 기기 것만 있으면 `device`가 없다. */
export function unwrapOut<T>(v: T): { device?: Device; value: T } {
  let device: Device | undefined;
  const value = walk(v, '', (s, k) => {
    if (!ID_KEYS.has(k) && !PATH_KEYS.has(k)) return s;
    const r = splitRef(s);
    if (r.device === LOCAL) return s;
    if (device !== undefined && device !== r.device) throw new Error('두 기기의 것을 한 요청에 담았다');
    device = r.device;
    return r.path;
  }) as T;
  return device === undefined ? { value: v } : { device, value };
}
