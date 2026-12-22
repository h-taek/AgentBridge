// 저장소 감시 구독(수 세기). 백엔드는 지켜볼 저장소 목록을 통째로 받는다. 화면의 여러 곳 — Git 패널 · 파일 패널의 git 표시 ·
// 열린 diff 탭 — 이 각자 폴더를 `acquireWatch`로 잡고 `release`로 놓는다. 어느 구독자도 남지 않은 폴더는 감시가 풀린다.
// 같은 틱 안의 잡기·놓기는 한 번의 목록 갱신으로 묶는다(트리가 다시 그려질 때 놓았다 바로 잡아도 백엔드는 모른다).
import { state } from '../../state/store';
import { rootsOf } from '../files/roots';
import { onHostReady, onlineHosts } from '../../core/devices';
import { deviceOf, LOCAL, type Device } from '../../core/ref';
import { forgetSubscription, gitChanged, gitWatchSet, type WatchItem } from './api';

const holds = new Map<string, Map<symbol, boolean>>();
/** 실패한 전송을 다시 보내기까지의 간격. */
export const RETRY_MS = 1000;
let flushing = false;
/** 기기마다 백엔드에 마지막으로 성공해서 적용된 목록(없으면 빈 목록이다). 성공한 것만 적는다. */
const applied = new Map<Device, string>();
let retry: ReturnType<typeof setTimeout> | undefined;
/** 기기마다 줄을 따로 세운다(느린 원격이 이 기기의 감시를 붙들지 않게). */
const queues = new Map<Device, Promise<void>>();

function snapshot(device: Device): WatchItem[] {
  return [...holds.entries()]
    .filter(([cwd]) => deviceOf(cwd) === device)
    .map(([cwd, who]) => ({ cwd, workTree: [...who.values()].some(Boolean) }))
    .sort((a, b) => (a.cwd < b.cwd ? -1 : a.cwd > b.cwd ? 1 : 0));
}

/** 그때의 최신 목록을 보낸다. 이미 적용된 목록이면 보내지 않고, 실패하면 곧 다시 보낸다. */
function send(): void {
  // 끊긴 기기에는 보내지 않는다. 다시 붙으면 보낸다.
  for (const device of [LOCAL, ...onlineHosts()]) queues.set(device, (queues.get(device) ?? Promise.resolve()).then(() => sendTo(device)));
}

async function sendTo(device: Device): Promise<void> {
  const items = snapshot(device);
  const key = JSON.stringify(items);
  if (key === (applied.get(device) ?? '[]')) return;
  try {
    await gitWatchSet(items, device);
    applied.set(device, key);
  } catch {
    clearTimeout(retry);
    retry = setTimeout(send, RETRY_MS);
  }
}

onHostReady((device) => {
  applied.delete(device);
  forgetSubscription(device);
  send();
  for (const { cwd } of snapshot(device)) gitChanged(cwd);
});

function schedule(): void {
  if (flushing) return;
  flushing = true;
  queueMicrotask(() => {
    flushing = false;
    send();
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
  applied.clear();
  clearTimeout(retry);
  queues.clear();
}
