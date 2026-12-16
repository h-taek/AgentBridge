// 백엔드 fs 모듈(src-tauri/src/fs)의 형 있는 감싸기. 편집기 탭(D4.2)·검색 창(D4.3)도 이 파일을 쓴다.
//
// 허용 경로는 열린 워크스페이스의 작업 공간 뿌리 전부와 core 설정 파일 하나다(그 밖은 `outside-root`). 뿌리는 roots.ts가
// 워크스페이스 목록이 바뀔 때마다 `fs_watch_set`으로 알린다. 그래서 여기 명령은 앞서 건 알리기가 끝난 뒤에 나간다 — 창을
// 되살린 직후 편집기 탭의 첫 읽기가 알리기보다 먼저 닿아 거절되지 않게.
import { Channel } from '@tauri-apps/api/core';
import { call } from '../../invoke';

export interface FsEntry {
  name: string;
  path: string;
  /** 링크면 따라간 결과가 폴더인지. */
  isDir: boolean;
  isSymlink: boolean;
}

export interface FsReadResult {
  /** 바이너리이거나 10MiB를 넘으면 null. */
  content: string | null;
  /** 내용이 같으면 같은 버전이다(자기 저장의 감시 메아리를 이것으로 거른다). */
  version: string;
  binary: boolean;
  tooLarge: boolean;
}

export interface FsFound {
  path: string;
  /** 찾은 뿌리. */
  root: string;
  /** 뿌리 폴더 이름부터 적은 경로. */
  relative: string;
}

export type FsChangeKind = 'create' | 'modify' | 'remove';

export interface FsChanges {
  /** core 설정 파일의 변경이면 null. */
  workspacePath: string | null;
  changes: { path: string; kind: FsChangeKind }[];
}

// ─── 뿌리 알리기와 줄 세우기 ───

let registering: Promise<void> = Promise.resolve();

/** 뿌리 알리기를 줄 세운다(roots.ts). 다른 명령은 이 줄이 빈 뒤에 나간다. */
export function queueRegistration(job: () => Promise<void>): Promise<void> {
  registering = registering.then(job, job).catch(() => undefined);
  return registering;
}

async function settled(): Promise<void> {
  // 같은 갱신에서 걸린 알리기(상태가 바뀐 직후의 효과)가 줄에 들어오도록 한 번 양보한다.
  await Promise.resolve();
  await registering;
}

async function fsCall<T>(command: string, args: Record<string, unknown>): Promise<T> {
  await settled();
  return call<T>(command, args);
}

export const fsWatchSet = (workspacePath: string, roots: string[]) =>
  call<void>('fs_watch_set', { workspacePath, roots });
export const fsPreviewRoot = (path: string | null) => call<void>('fs_preview_root', { path });

export const fsList = (dir: string) => fsCall<FsEntry[]>('fs_list', { dir });
export const fsRead = (path: string) => fsCall<FsReadResult>('fs_read', { path });
/** `expectedVersion`이 디스크 버전과 다르면 `conflict`(`data.diskVersion`)로 거절하고 쓰지 않는다. null이면 그냥 쓴다. */
export const fsWrite = (path: string, content: string, expectedVersion: string | null) =>
  fsCall<{ version: string }>('fs_write', { path, content, expectedVersion });
/** 이미 있으면 `invalid`(`data.reason: 'exists'`). */
export const fsCreate = (path: string, isDir: boolean) => fsCall<void>('fs_create', { path, isDir });
/** 받을 이름이 이미 있으면 `invalid`(`data.reason: 'exists'`). 뿌리 자체는 `data.reason: 'root'`. */
export const fsRename = (from: string, to: string) => fsCall<void>('fs_rename', { from, to });
export const fsTrash = (path: string) => fsCall<void>('fs_trash', { path });
export const fsReveal = (path: string) => fsCall<void>('fs_reveal', { path });
/** 초점 워크스페이스의 작업 공간 뿌리 전부에서 파일 이름을 찾는다(`.gitignore`·기본 제외 목록은 빼고). */
export const fsFind = (workspacePath: string, query: string, limit: number) =>
  fsCall<FsFound[]>('fs_find', { workspacePath, query, limit });

// ─── 감시 ───

const listeners = new Set<(c: FsChanges) => void>();
let subscribed: Promise<void> | null = null;

/** 바뀐 경로를 받는다(100ms씩 묶여 온다). 처음 부를 때 채널을 건다. */
export function onFsChanges(fn: (c: FsChanges) => void): () => void {
  listeners.add(fn);
  subscribed ??= (() => {
    const channel = new Channel<FsChanges>();
    channel.onmessage = (msg) => {
      for (const l of [...listeners]) l(msg);
    };
    return call<void>('fs_subscribe', { channel }).catch(() => {
      subscribed = null;
    });
  })();
  return () => listeners.delete(fn);
}
