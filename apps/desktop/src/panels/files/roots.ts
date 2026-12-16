// 작업 공간 구성(spec/02 6.1절 •7.1). 워크스페이스마다 레포 폴더가 기본 뿌리이고, 사용자가 더한 폴더(`extraRoots`)는 앱 저장소
// `workspaces.json`에 둔다(깨진 파일이면 기본값). 열린 워크스페이스 전부의 뿌리를 백엔드에 알린다(`fs_watch_set` — 허용 경로와
// 감시 대상). 새 세션 화면이 열린 워크스페이스 밖 폴더를 고르면 그 폴더를 미리 보기 뿌리로 알린다(목록 읽기만 된다).
import { createEffect, createRoot } from 'solid-js';
import { createStore, produce, unwrap } from 'solid-js/store';
import { readWorkspaces, writeWorkspaces } from '../../app_store/api';
import { state } from '../../state/store';
import { fsPreviewRoot, fsWatchSet, queueRegistration } from './api';

const [extra, setExtra] = createStore<Record<string, string[]>>({});

/** 워크스페이스의 뿌리. 레포 폴더가 늘 첫 뿌리다. */
export function rootsOf(workspacePath: string): string[] {
  return [workspacePath, ...(extra[workspacePath] ?? [])];
}

/** 미리 보기 뿌리: 새 세션 화면이 고른 폴더가 열린 워크스페이스가 아니면 그 폴더. */
export function previewRoot(): string | null {
  const folder = state.center === 'new-session' ? state.newSessionFolder : null;
  if (!folder || state.workspaces.some((w) => w.path === folder)) return null;
  return folder;
}

let loading: Promise<void> | null = null;
let saving: Promise<void> = Promise.resolve();

function load(): Promise<void> {
  loading ??= readWorkspaces()
    .then((file) => {
      const next: Record<string, string[]> = {};
      for (const [path, w] of Object.entries(file.workspaces)) next[path] = [...w.extraRoots];
      setExtra(next);
    })
    .catch(() => undefined);
  return loading;
}

function save(): Promise<void> {
  saving = saving
    .then(() => {
      const workspaces: Record<string, { extraRoots: string[] }> = {};
      for (const [path, roots] of Object.entries(unwrap(extra))) {
        if (roots.length) workspaces[path] = { extraRoots: [...roots] };
      }
      return writeWorkspaces({ workspaces });
    })
    .catch(() => undefined);
  return saving;
}

/** 폴더를 뿌리로 더한다. 이미 뿌리인 것은 건너뛴다. */
export async function addRoots(workspacePath: string, paths: string[]): Promise<void> {
  await load();
  const have = new Set(rootsOf(workspacePath));
  const add = paths.filter((p) => !have.has(p));
  if (!add.length) return;
  setExtra(
    produce((s) => {
      s[workspacePath] = [...(s[workspacePath] ?? []), ...add];
    }),
  );
  await save();
}

/** 더한 뿌리를 뺀다(레포 폴더는 빼지 않는다). */
export async function removeRoot(workspacePath: string, root: string): Promise<void> {
  await load();
  if (!(extra[workspacePath] ?? []).includes(root)) return;
  setExtra(
    produce((s) => {
      s[workspacePath] = s[workspacePath].filter((r) => r !== root);
    }),
  );
  await save();
}

/** 앱이 뜰 때 한 번: 구성을 읽고, 열린 워크스페이스의 뿌리와 미리 보기 뿌리를 바뀔 때마다 백엔드에 알린다. */
export function startFileRoots(): () => void {
  const loaded = load();
  return createRoot((dispose) => {
    const sent = new Map<string, string>();
    createEffect(() => {
      const want = new Map(state.workspaces.map((w) => [w.path, rootsOf(w.path)] as const));
      for (const [path, roots] of want) {
        const key = JSON.stringify(roots);
        if (sent.get(path) === key) continue;
        sent.set(path, key);
        void queueRegistration(() => loaded.then(() => fsWatchSet(path, rootsOf(path))).catch(() => undefined));
      }
      for (const path of [...sent.keys()]) {
        if (want.has(path)) continue;
        sent.delete(path);
        void queueRegistration(() => fsWatchSet(path, []).catch(() => undefined));
      }
    });
    let preview: string | null | undefined;
    createEffect(() => {
      const next = previewRoot();
      if (next === preview) return;
      preview = next;
      void queueRegistration(() => fsPreviewRoot(next).catch(() => undefined));
    });
    return dispose;
  });
}
