// 앱 저장소 감싸기. 백엔드 명령 `app_store_read`·`app_store_write`(src-tauri/src/app_store)를 형 있게 부른다.
// 깨졌거나 모르는 `version`인 파일은 백엔드가 `<이름>.broken-<시각>.json`으로 옮기고 `null`을 돌려준다.
// 그때 보내는 이벤트는 `onStoreBroken`으로 받아 알림을 띄운다(앞서 일어난 것도 구독하는 순간 받는다).
// 옮기지 못했으면 원본은 그 자리에 그대로 있고 `file`은 null, `error`에 사유가 있다. 그 이름은 `isStoreBlocked`가 참이고,
// 백엔드도 그 이름의 쓰기를 거절한다(원본 보존). 다음 읽기에서 정상으로 읽히거나 옮겨지면 푼다.
// 앱 설정을 쓰면 `onAppSettings` 구독자에게 쓴 값을 알린다(열린 터미널이 글꼴 크기를 따른다).
import { listen } from '@tauri-apps/api/event';
import { createSignal } from 'solid-js';
import { call } from '../invoke';
import { DEFAULT_WORKSPACES, withDefaults, type AppSettings, type WorkspacesFile } from './files';

const FORMAT_VERSION = 1;

export interface BrokenStoreFile {
  /** 읽으려던 저장소 이름(`app-settings` 등). */
  name: string;
  /** 옮겨 둔 파일 이름. 옮기지 못했으면 null. */
  file: string | null;
  /** 옮기지 못한 사유. */
  error?: string | null;
}

const broken: BrokenStoreFile[] = [];
const subscribers = new Set<(b: BrokenStoreFile) => void>();
let listening: Promise<void> | null = null;

const [blockedNames, setBlockedNames] = createSignal<ReadonlySet<string>>(new Set());
/** 이름마다 깨진 파일 알림이 온 횟수. 읽기 중에 알림이 왔는지 가릴 때 쓴다. */
const brokenSeq = new Map<string, number>();

/** 옮기지 못한 깨진 파일 때문에 이 이름의 쓰기가 막혀 있는가. */
export const isStoreBlocked = (name: string): boolean => blockedNames().has(name);

function setBlocked(name: string, blocked: boolean): void {
  setBlockedNames((prev) => {
    const next = new Set(prev);
    if (blocked) next.add(name);
    else next.delete(name);
    return next;
  });
}

/**
 * 읽기 전에 이벤트 구독이 끝나 있어야 첫 읽기에서 옮긴 파일의 알림을 놓치지 않는다. 구독이 실패해도 읽기는 막지 않고
 * (이 Promise는 거부되지 않는다) 다음 읽기에서 다시 구독을 시도한다.
 */
function ensureListening(): Promise<void> {
  listening ??= listen<BrokenStoreFile>('app-store:broken', (event) => {
    const b = event.payload;
    brokenSeq.set(b.name, (brokenSeq.get(b.name) ?? 0) + 1);
    setBlocked(b.name, b.file === null);
    broken.push(b);
    for (const fn of subscribers) fn(b);
  }).then(
    () => undefined,
    () => {
      listening = null;
    },
  );
  return listening;
}

export function onStoreBroken(fn: (b: BrokenStoreFile) => void): () => void {
  for (const b of broken) fn(b);
  subscribers.add(fn);
  return () => subscribers.delete(fn);
}

export async function readStore<T extends object>(name: string): Promise<T | null> {
  await ensureListening();
  const seen = brokenSeq.get(name) ?? 0;
  const stored = await call<(T & { version?: number }) | null>('app_store_read', { name });
  // 이 읽기 중에 깨진 파일 알림이 없었으면 파일이 정상이거나 없다는 뜻이므로 막음을 푼다.
  if ((brokenSeq.get(name) ?? 0) === seen) setBlocked(name, false);
  if (!stored) return null;
  const { version: _version, ...rest } = stored;
  return rest as unknown as T;
}

export async function writeStore<T extends object>(name: string, data: T): Promise<void> {
  await call('app_store_write', { name, value: { ...data, version: FORMAT_VERSION } });
}

export async function readAppSettings(): Promise<AppSettings> {
  return withDefaults(await readStore<Partial<AppSettings>>('app-settings'));
}

const appListeners = new Set<(s: AppSettings) => void>();

/** 앱 설정이 저장됐을 때 쓴 값을 받는다. 돌려받은 함수로 끈다. */
export function onAppSettings(fn: (s: AppSettings) => void): () => void {
  appListeners.add(fn);
  return () => appListeners.delete(fn);
}

export async function writeAppSettings(settings: AppSettings): Promise<void> {
  await writeStore('app-settings', settings);
  const saved = withDefaults(settings);
  for (const fn of appListeners) fn(saved);
}

export async function readWorkspaces(): Promise<WorkspacesFile> {
  return (await readStore<WorkspacesFile>('workspaces')) ?? structuredClone(DEFAULT_WORKSPACES);
}
export const writeWorkspaces = (file: WorkspacesFile) => writeStore('workspaces', file);

/** `state/`의 `serialize()` 결과. 형식은 D2가 정하므로 여기서는 불투명한 JSON이다. */
export const readWindowState = () => readStore<Record<string, unknown>>('window-state');
export const writeWindowState = (state: Record<string, unknown>) => writeStore('window-state', state);
