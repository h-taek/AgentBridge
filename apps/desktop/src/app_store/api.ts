// 앱 저장소 감싸기. 백엔드 명령 `app_store_read`·`app_store_write`(src-tauri/src/app_store)를 형 있게 부른다.
// 깨졌거나 모르는 `version`인 파일은 백엔드가 `<이름>.broken-<시각>.json`으로 옮기고 `null`을 돌려준다.
// 그때 보내는 이벤트는 `onStoreBroken`으로 받아 알림을 띄운다(앞서 일어난 것도 구독하는 순간 받는다).
// 옮기지 못했으면 원본은 그 자리에 그대로 있고 `file`은 null, `error`에 사유가 있다.
import { listen } from '@tauri-apps/api/event';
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

/**
 * 읽기 전에 이벤트 구독이 끝나 있어야 첫 읽기에서 옮긴 파일의 알림을 놓치지 않는다. 구독이 실패해도 읽기는 막지 않고
 * (이 Promise는 거부되지 않는다) 다음 읽기에서 다시 구독을 시도한다.
 */
function ensureListening(): Promise<void> {
  listening ??= listen<BrokenStoreFile>('app-store:broken', (event) => {
    broken.push(event.payload);
    for (const fn of subscribers) fn(event.payload);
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
  const stored = await call<(T & { version?: number }) | null>('app_store_read', { name });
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
export const writeAppSettings = (settings: AppSettings) => writeStore('app-settings', settings);

export async function readWorkspaces(): Promise<WorkspacesFile> {
  return (await readStore<WorkspacesFile>('workspaces')) ?? structuredClone(DEFAULT_WORKSPACES);
}
export const writeWorkspaces = (file: WorkspacesFile) => writeStore('workspaces', file);

/** `state/`의 `serialize()` 결과. 형식은 D2가 정하므로 여기서는 불투명한 JSON이다. */
export const readWindowState = () => readStore<Record<string, unknown>>('window-state');
export const writeWindowState = (state: Record<string, unknown>) => writeStore('window-state', state);
