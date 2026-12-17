// 저장소 감시 구독(수 세기). 백엔드는 지켜볼 저장소 목록을 통째로 받는다. 화면의 여러 곳 — Git 패널 · 파일 패널의 git 표시 ·
// 열린 diff 탭 — 이 각자 폴더를 `acquireWatch`로 잡고 `release`로 놓는다. 어느 구독자도 남지 않은 폴더는 감시가 풀린다.
// 같은 틱 안의 잡기·놓기는 한 번의 목록 갱신으로 묶는다(트리가 다시 그려질 때 놓았다 바로 잡아도 백엔드는 모른다).
import { state } from '../../state/store';
import { rootsOf } from '../files/roots';
import { gitWatchSet, type WatchItem } from './api';

const holds = new Map<string, Map<symbol, boolean>>();
let flushing = false;
let lastSent: string | null = null;
let queue: Promise<void> = Promise.resolve();

function snapshot(): WatchItem[] {
  return [...holds.entries()]
    .map(([cwd, who]) => ({ cwd, workTree: [...who.values()].some(Boolean) }))
    .sort((a, b) => (a.cwd < b.cwd ? -1 : a.cwd > b.cwd ? 1 : 0));
}

function schedule(): void {
  if (flushing) return;
  flushing = true;
  queueMicrotask(() => {
    flushing = false;
    const items = snapshot();
    const key = JSON.stringify(items);
    if (key === lastSent) return;
    lastSent = key;
    queue = queue
      .then(() => gitWatchSet(items))
      .catch(() => {
        // 실패하면 다음 변경 때 같은 목록이어도 다시 보낸다.
        if (lastSent === key) lastSent = null;
      });
  });
}

/**
 * 이 폴더의 저장소 감시를 잡는다. 돌려받은 함수로 놓는다(두 번 불러도 한 번만 놓는다). `workTree`: 그 폴더의 작업 파일
 * 변경도 본다 — D4 파일 감시가 못 보는 폴더일 때(`needsWorkTree`).
 */
export function acquireWatch(cwd: string, workTree: boolean): () => void {
  const token = Symbol(cwd);
  let who = holds.get(cwd);
  if (!who) holds.set(cwd, (who = new Map()));
  who.set(token, workTree);
  schedule();
  return () => {
    const cur = holds.get(cwd);
    if (!cur?.delete(token)) return;
    if (cur.size === 0) holds.delete(cwd);
    schedule();
  };
}

/** 그 폴더 파일의 변경이 D4 파일 감시에 잡히는지: 열린 워크스페이스의 작업 공간 뿌리 안이면 잡힌다. */
export function coveredByFileWatch(cwd: string, roots: readonly string[]): boolean {
  return roots.some((r) => cwd === r || cwd.startsWith(r.endsWith('/') ? r : `${r}/`));
}

/** 열린 어느 워크스페이스의 뿌리에도 안 드는 폴더(격리 서브의 worktree)면 작업 트리도 감시해야 한다. */
export function needsWorkTree(cwd: string): boolean {
  return !state.workspaces.some((w) => coveredByFileWatch(cwd, rootsOf(w.path)));
}

/** 시험용. */
export function resetWatchForTest(): void {
  holds.clear();
  flushing = false;
  lastSent = null;
  queue = Promise.resolve();
}
