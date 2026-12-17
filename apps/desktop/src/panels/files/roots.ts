// 작업 공간 구성(spec/02 6.1절 •7.1). 워크스페이스마다 레포 폴더가 기본 뿌리이고, 사용자가 더한 폴더(`extraRoots`)는 앱 저장소
// `workspaces.json`에 둔다(깨진 파일이면 기본값, `extraRoots`가 빠진 항목은 빈 목록). 쓰지 못하면 알리고 화면의 구성을
// 되돌린다. 열린 워크스페이스 전부의 뿌리를 백엔드에 알린다(`fs_watch_set` — 허용 경로와 감시 대상). 새 세션 화면이 열린
// 워크스페이스 밖 폴더를 고르면 그 폴더를 미리 보기 뿌리로 알린다(목록 읽기만 된다).
import { createEffect, createRoot } from 'solid-js';
import { createStore, produce, reconcile, unwrap } from 'solid-js/store';
import { readWorkspaces, writeWorkspaces } from '../../app_store/api';
import { t } from '../../i18n';
import { toast } from '../../overlays';
import { state } from '../../state/store';
import { fsPreviewRoot, fsWatchSet, generationChanged, isGenerationError, queueRegistration, resetGeneration } from './api';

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
/** 구성 바꾸기 줄. 바꾸기·쓰기·(실패 때) 되돌리기를 한 작업으로 줄 세운다 — 앞 쓰기가 실패해 되돌릴 때 뒤 변경을 지우지 않게. */
let changing: Promise<void> = Promise.resolve();

/** 항목 하나의 `extraRoots`. 빠졌거나 목록이 아니면 빈 목록이다. */
function extraOf(entry: unknown): string[] {
  const roots = (entry as { extraRoots?: unknown } | null)?.extraRoots;
  return Array.isArray(roots) ? roots.filter((r): r is string => typeof r === 'string') : [];
}

function load(): Promise<void> {
  loading ??= readWorkspaces()
    .then((file) => {
      const next: Record<string, string[]> = {};
      for (const [path, w] of Object.entries(file.workspaces ?? {})) next[path] = extraOf(w);
      setExtra(next);
    })
    .catch(() => undefined);
  return loading;
}

/** 구성을 바꾸고 쓴다. `change`가 거짓을 돌려주면 바꾼 것이 없다. 쓰지 못하면 알리고 바꾸기 전으로 되돌린다. */
function change(apply: () => boolean): Promise<void> {
  changing = changing.then(async () => {
    await load();
    const before = structuredClone(unwrap(extra)) as Record<string, string[]>;
    if (!apply()) return;
    const workspaces: Record<string, { extraRoots: string[] }> = {};
    for (const [path, roots] of Object.entries(unwrap(extra))) {
      if (roots.length) workspaces[path] = { extraRoots: [...roots] };
    }
    try {
      await writeWorkspaces({ workspaces });
    } catch (e) {
      setExtra(reconcile(before));
      void toast({ kind: 'error', message: t('files.saveRootsFailed', [e instanceof Error ? e.message : String(e)]) });
    }
  });
  return changing;
}

/** 폴더를 뿌리로 더한다. 이미 뿌리인 것은 건너뛴다. */
export function addRoots(workspacePath: string, paths: string[]): Promise<void> {
  return change(() => {
    const have = new Set(rootsOf(workspacePath));
    const add = paths.filter((p) => !have.has(p));
    if (!add.length) return false;
    setExtra(
      produce((s) => {
        s[workspacePath] = [...(s[workspacePath] ?? []), ...add];
      }),
    );
    return true;
  });
}

/** 더한 뿌리를 뺀다(레포 폴더는 빼지 않는다). */
export function removeRoot(workspacePath: string, root: string): Promise<void> {
  return change(() => {
    if (!(extra[workspacePath] ?? []).includes(root)) return false;
    setExtra(
      produce((s) => {
        s[workspacePath] = s[workspacePath].filter((r) => r !== root);
      }),
    );
    return true;
  });
}

/**
 * 앱이 뜰 때 한 번: 구성을 읽고, 열린 워크스페이스의 뿌리와 미리 보기 뿌리를 바뀔 때마다 백엔드에 알린다. 알리기가 지난 문서
 * 세대로 거절되면(문서가 세대를 받은 뒤 페이지 로드 훅이 세대를 올림 — 훅은 앞서 알린 것도 지운다) 세대를 다시 받아 알린 것을
 * 모두 다시 보낸다. 거절이 오지 않아도(그 뒤 알릴 일이 없음) 페이지 로드가 끝나면 세대를 확인해 바뀌었으면 다시 보낸다.
 */
export function startFileRoots(): () => void {
  const loaded = load();
  return createRoot((dispose) => {
    const sent = new Map<string, string>();
    let preview: string | null | undefined;
    let resyncing = false;

    const resync = () => {
      if (resyncing) return;
      resyncing = true;
      resetGeneration();
      for (const path of sent.keys()) void queueRegistration(() => send(() => fsWatchSet(path, rootsOf(path))));
      if (preview !== undefined) {
        const p = preview;
        void queueRegistration(() => send(() => fsPreviewRoot(p)));
      }
      void queueRegistration(async () => {
        resyncing = false;
      });
    };
    const send = (job: () => Promise<void>) =>
      loaded.then(job).catch((e: unknown) => {
        if (isGenerationError(e)) resync();
      });

    const verify = () =>
      void queueRegistration(async () => {
        if (await generationChanged().catch(() => false)) resync();
      });
    window.addEventListener('load', verify, { once: true });
    if (document.readyState === 'complete') verify();

    createEffect(() => {
      const want = new Map(state.workspaces.map((w) => [w.path, rootsOf(w.path)] as const));
      for (const [path, roots] of want) {
        const key = JSON.stringify(roots);
        if (sent.get(path) === key) continue;
        sent.set(path, key);
        void queueRegistration(() => send(() => fsWatchSet(path, rootsOf(path))));
      }
      for (const path of [...sent.keys()]) {
        if (want.has(path)) continue;
        sent.delete(path);
        void queueRegistration(() => send(() => fsWatchSet(path, [])));
      }
    });
    createEffect(() => {
      const next = previewRoot();
      if (next === preview) return;
      preview = next;
      void queueRegistration(() => send(() => fsPreviewRoot(next)));
    });
    return dispose;
  });
}
