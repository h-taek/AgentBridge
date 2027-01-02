// 백엔드 fs 모듈(src-tauri/src/fs)의 형 있는 감싸기. 편집기 탭(D4.2)·검색 창(D4.3)도 이 파일을 쓴다.
//
// 경로 제한은 없다(spec/03 14절). 워크스페이스의 뿌리(감시 대상, 이름 찾기 범위)는 roots.ts가 워크스페이스 목록이 바뀔 때마다
// `fs_watch_set`으로 알린다. 그래서 여기 명령은 앞서 건 알리기가 끝난 뒤에 나간다 — 창을 되살린 직후 검색 창의 첫 찾기가
// 알리기보다 먼저 닿아 '모르는 워크스페이스'로 거절되지 않게. 알리기에는 이 문서의 세대(`fs_generation`)를 싣는다 —
// 다시 불러온 문서 앞의 문서가 늦게 보낸 알리기를 백엔드가 버린다.
import { Channel } from '@tauri-apps/api/core';
import { AppError, call, sendText } from '../../invoke';
import { onHostReady, onlineHosts } from '../../core/devices';
import { deviceOf, LOCAL, unwrapOut, wrapIn, type Device } from '../../core/ref';
import { joined, sized, type Text } from '../../tabs/editor/text';

export interface FsEntry {
  name: string;
  path: string;
  /** 링크면 따라간 결과가 폴더인지. */
  isDir: boolean;
  isSymlink: boolean;
}

interface Read<T> {
  /** 바이너리이거나 큰 파일 확인 기준(500MiB)을 넘으면(force 없이) null. */
  content: T | null;
  /** 내용이 같으면 같은 버전이다(자기 저장의 감시 메아리를 이것으로 거른다). */
  version: string;
  binary: boolean;
  tooLarge: boolean;
  /** `known`으로 준 버전 그대로다(내용은 null이다). */
  unchanged?: boolean;
}

export type FsReadResult = Read<string>;

export interface FsText extends Read<Text> {
  /** 이 기기의 남은 메모리로는 열 수 없다(내용은 null이다). */
  noMemory?: boolean;
}

export interface FsFound {
  path: string;
  /** 찾은 뿌리. */
  root: string;
  /** 뿌리 폴더 이름부터 적은 경로. */
  relative: string;
}

export type FsChangeKind = 'create' | 'modify' | 'remove' | 'rescan';

export interface FsChanges {
  /** core 설정 파일의 변경이면 null. */
  workspacePath: string | null;
  /**
   * `rescan`: 감시가 넘쳤거나 놓쳤을 수 있다 — 이 폴더 아래를 모두 다시 읽는다. `isDir`: 있는 항목(create·modify)이 폴더인지
   * (링크는 따라간 결과).
   */
  changes: { path: string; kind: FsChangeKind; isDir?: boolean }[];
}

// ─── 뿌리 알리기와 줄 세우기 ───

/** 기기마다 따로 센다. 느린 원격이 이 기기의 파일 명령을 붙들지 않게 한다. */
const registering = new Map<Device, Promise<void>>();

/** 뿌리 알리기를 줄 세운다(roots.ts). 다른 명령은 이 줄이 빈 뒤에 나간다. */
export function queueRegistration(job: () => Promise<void>, device: Device = LOCAL): Promise<void> {
  const next = (registering.get(device) ?? Promise.resolve()).then(job, job).catch(() => undefined);
  registering.set(device, next);
  return next;
}

async function settled(device: Device): Promise<void> {
  // 같은 갱신에서 걸린 알리기(상태가 바뀐 직후의 효과)가 줄에 들어오도록 한 번 양보한다.
  await Promise.resolve();
  await registering.get(device);
}

async function fsCall<T>(command: string, args: Record<string, unknown>): Promise<T> {
  await settled(unwrapOut(args).device ?? LOCAL);
  return call<T>(command, args);
}

const generations = new Map<Device, Promise<number>>();

/** 뿌리 알리기가 지난 세대로 거절됐는지. 그러면 `resetGeneration` 뒤 알린 것을 모두 다시 보낸다(roots.ts). */
export function isGenerationError(e: unknown): boolean {
  return e instanceof AppError && e.kind === 'unavailable' && (e.data as { reason?: string } | undefined)?.reason === 'generation';
}

/** 쥐고 있던 세대를 버린다. 다음 알리기가 세대를 다시 묻는다. */
export function resetGeneration(device: Device = LOCAL): void {
  generations.delete(device);
}

/** 쥐고 있는 세대가 백엔드의 지금 세대와 다른지(페이지 로드 훅이 그 뒤 세대를 올렸는지). 아직 쥔 것이 없으면 거짓. */
export async function generationChanged(): Promise<boolean> {
  const generation = generations.get(LOCAL);
  if (!generation) return false;
  const [mine, now] = await Promise.all([generation.catch(() => null), call<number>('fs_generation')]);
  return mine !== null && mine !== now;
}

/** 이 문서의 세대. 처음 한 번 묻는다(실패하면 다음에 다시). */
function docGeneration(device: Device): Promise<number> {
  let g = generations.get(device);
  if (!g) {
    g = call<number>('fs_generation', {}, device).catch((e: unknown) => {
      generations.delete(device);
      throw e;
    });
    generations.set(device, g);
  }
  return g;
}

/** `itemPaths`: 뿌리 밖에서 섹션에 넣은 항목(감시와 이름 찾기). `layoutPath`: 구성 파일(감시만). 둘 다 아직 없어도 된다. */
export const fsWatchSet = async (workspacePath: string, roots: string[], itemPaths: string[], layoutPath: string | null) =>
  call<void>('fs_watch_set', { generation: await docGeneration(deviceOf(workspacePath)), workspacePath, roots, itemPaths, layoutPath });

export const fsList = (dir: string) => fsCall<FsEntry[]>('fs_list', { dir });
/** Windows 기기에 마운트된 드라이브의 뿌리 경로(`C:/` 등). */
export const fsDrives = (device: Device) => call<string[]>('fs_drives', {}, device);
/**
 * 파일의 글을 조각으로 읽는다. 큰 파일도 한 조각씩 받아 메모리를 두 벌 쓰지 않는다. `force`면 큰 파일 확인 기준을 넘어도 읽는다(사용자가
 * 확인했다). `known`은 이미 아는 버전이고, 그대로면 내용 없이 `unchanged`다.
 */
export async function fsReadText(path: string, { force = false, known }: { force?: boolean; known?: string } = {}): Promise<FsText> {
  type First = FsReadResult & { size: number; more?: number };
  const { size, more, ...first } = await fsCall<First>('fs_read', { path, force, known });
  if (more === undefined) return { ...first, content: first.content === null ? null : [first.content] };
  const device = deviceOf(path);
  // 글은 이 기기의 화면이 다 들고 있다. 메모리가 모자란 채 열면 웹 엔진이 화면을 죽인다.
  if (!(await call<boolean>('fs_fits', { size }))) {
    await call<void>('fs_pieces_drop', { id: more }, device);
    return { ...first, content: null, noMemory: true };
  }
  const content = [first.content!];
  for (;;) {
    const piece = await call<{ content: string | null; version: string | null }>('fs_read_more', { id: more }, device);
    if (piece.content === null) return { ...first, content: null, binary: true };
    content.push(piece.content);
    if (piece.version !== null) return { ...first, content, version: piece.version };
  }
}

/** 작은 파일(설정 등)의 글. */
export async function fsRead(path: string): Promise<FsReadResult> {
  const r = await fsReadText(path);
  return { ...r, content: r.content && joined(r.content) };
}

/** 이보다 긴 글은 조각으로 나눠 보낸다. */
const WRITE_PIECE = 4 * 1024 * 1024;

/**
 * `expectedVersion`이 디스크 버전과 다르면 `conflict`(`data.diskVersion`)로 거절하고 쓰지 않는다. null이면 파일이 없을 때만
 * 만든다(있으면 `conflict`). 같은 폴더의 임시 파일에 써서 바꿔 넣는다(링크는 대상에 쓰고, 하드 링크는 끊어진다). 조각을 보내는 동안에는
 * 원래 파일을 건드리지 않는다.
 */
export async function fsWriteText(path: string, content: Iterable<string>, expectedVersion: string | null): Promise<{ version: string }> {
  const pieces = sized(content, WRITE_PIECE);
  const first = pieces.next().value ?? '';
  const second = pieces.next();
  if (second.done) return fsWrite(path, first, expectedVersion);
  const device = deviceOf(path);
  await settled(device);
  const all = (function* () {
    yield first;
    yield second.value;
    yield* pieces;
  })();
  const id = await sendPieces(all, device);
  return fsCall('fs_write_end', { id, path, expectedVersion });
}

/** 글을 조각으로 보내 두고 번호를 받는다. 실패하면 보낸 것을 버린다. */
async function sendPieces(pieces: Iterable<string>, device: Device, stopped: () => boolean = () => false): Promise<number> {
  const id = await call<number>('fs_write_start', {}, device);
  try {
    for (const piece of pieces) {
      if (stopped()) throw new Error('그만뒀다');
      await sendText('fs_write_more', { id }, piece, device);
    }
    return id;
  } catch (e) {
    void call('fs_pieces_drop', { id }, device).catch(() => undefined);
    throw e;
  }
}

/**
 * 두 글을 이 기기의 백엔드에서 줄로 견준다. 바뀐 자리(tabs/diff/rows.ts의 `parseChanges`)를 돌려준다. 그만뒀거나 메모리가 모자라면
 * null이다.
 */
export async function fsCompare(a: Iterable<string>, b: Iterable<string>, stopped: () => boolean): Promise<string | null> {
  const ids: number[] = [];
  try {
    for (const text of [a, b]) ids.push(await sendPieces(sized(text, WRITE_PIECE), LOCAL, stopped));
    return (await call<{ changes: string | null }>('fs_compare', { old: ids[0], new: ids[1] })).changes;
  } catch (e) {
    for (const id of ids) void call('fs_pieces_drop', { id }).catch(() => undefined);
    if (stopped()) return null;
    throw e;
  }
}

/** 글자 하나를 쓴다. 규칙은 `fsWriteText`와 같다. */
export const fsWrite = (path: string, content: string, expectedVersion: string | null) =>
  fsCall<{ version: string }>('fs_write', { path, content, expectedVersion });
/** 이미 있으면 `invalid`(`data.reason: 'exists'`). */
export const fsCreate = (path: string, isDir: boolean) => fsCall<void>('fs_create', { path, isDir });
/** 받을 이름이 이미 있으면 `invalid`(`data.reason: 'exists'`). 뿌리 자체는 `data.reason: 'root'`. */
export const fsRename = (from: string, to: string) => fsCall<void>('fs_rename', { from, to });
/**
 * 항목들을 폴더 `dir`로 복사한다(파일 트리에 놓기). 같은 이름이 있으면 `replace`가 아닐 때 복사하지 않고 `invalid`
 * (`data.reason: 'exists'`, `data.names`). `replace`면 있던 것을 휴지통에 넣고 복사한다. 복사한 경로를 돌려준다.
 */
export const fsCopy = (sources: string[], dir: string, replace: boolean) => fsCall<string[]>('fs_copy', { sources, dir, replace });
/**
 * 항목들을 폴더 `dir`로 옮긴다(파일 트리 줄을 트리에 놓기). 거절은 `fsCopy`와 같다. 도중에 멈췄으면 `failed`에 이유가 있고, 앞서
 * 옮긴 것은 `moved`에 있다.
 */
export const fsMove = (sources: string[], dir: string, replace: boolean) =>
  fsCall<{ moved: { from: string; to: string }[]; failed: string | null }>('fs_move', { sources, dir, replace });
export const fsTrash = (path: string) => fsCall<void>('fs_trash', { path });
export const fsReveal = (path: string) => fsCall<void>('fs_reveal', { path });
/** 폴더의 실제 경로(심볼릭 링크를 푼 것). */
export const fsRealPath = (path: string) => fsCall<string>('fs_real_path', { path });
export const fsSize = (path: string) => fsCall<number>('fs_size', { path });
/** 초점 워크스페이스의 작업 공간 뿌리 전부에서 파일 이름을 찾는다(`.gitignore`·기본 제외 목록은 빼고). */
export const fsFind = (workspacePath: string, query: string, limit: number) =>
  fsCall<FsFound[]>('fs_find', { workspacePath, query, limit });

/** 도는 파일 이름 찾기를 멈춘다(검색을 지웠거나 창을 닫았을 때). */
export const fsFindCancel = (device: Device = LOCAL) => call<void>('fs_find_cancel', {}, device);

// ─── 감시 ───

const listeners = new Set<(c: FsChanges) => void>();
let subscribed: Promise<void> | null = null;
const deliver = (msg: FsChanges) => {
  for (const l of [...listeners]) l(msg);
};

function subscribe(device: Device): Promise<void> {
  const channel = new Channel<FsChanges>();
  channel.onmessage = (msg) => deliver(wrapIn(device, msg));
  return call<void>('fs_subscribe', { channel }, device);
}

onHostReady((device) => {
  if (subscribed) void subscribe(device).catch(() => undefined);
});

/** 끊긴 동안의 변경은 알 수 없다. 그 폴더들을 모두 다시 읽게 한다. */
export const rescan = (workspacePath: string, roots: string[]): void =>
  deliver({ workspacePath, changes: roots.map((path) => ({ path, kind: 'rescan' })) });

/** 바뀐 경로를 받는다(100ms씩 묶여 온다). 처음 부를 때 채널을 건다. */
export function onFsChanges(fn: (c: FsChanges) => void): () => void {
  listeners.add(fn);
  if (!subscribed) {
    subscribed = subscribe(LOCAL).catch(() => {
      subscribed = null;
    });
    for (const device of onlineHosts()) void subscribe(device).catch(() => undefined);
  }
  return () => listeners.delete(fn);
}
