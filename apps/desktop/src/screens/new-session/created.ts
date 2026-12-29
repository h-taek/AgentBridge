// 제출한 뒤 세션이 만들어졌는지 지켜본다. 첫 지시와 파일은 session.create가 성공한 뒤에만 비운다: 세션 탭이 { pending }인 동안은
// 기다리고, 탭 데이터가 { sessionId }로 바뀌면 성공이고, 탭이 사라지면(만들기 실패로 닫힘) 비우지 않는다.
import { createEffect, createRoot, createSignal } from 'solid-js';
import type { Tab, WorkspaceView } from '../../state/model';
import { state } from '../../state/store';

export type CreateState = 'pending' | 'created' | 'gone';

export function allTabs(workspaces: readonly WorkspaceView[]): Tab[] {
  return workspaces.flatMap((w) => Object.values(w.groups).flatMap((g) => g.tabs));
}

/** 새 세션을 담은 탭 하나의 상태. */
export function createState(tabs: readonly Tab[], tabId: string): CreateState {
  const tab = tabs.find((t) => t.id === tabId);
  if (!tab) return 'gone';
  const data = tab.data as { pending?: unknown } | null;
  return data && typeof data === 'object' && 'pending' in data ? 'pending' : 'created';
}

/** 입력 칸의 지금 내용과 마지막으로 제출한 내용. 파일은 이름표 id 목록이다. */
export interface Composer {
  prompt: string;
  files: readonly number[];
}

/** 마지막으로 제출한 내용. 되돌림이 늦게 와도 그 뒤 입력 칸이 바뀌었는지 가르는 데 쓴다. */
let submission: Composer | null = null;
export const noteSubmission = (c: Composer): void => {
  submission = c;
};

/**
 * 세션 만들기 실패의 되돌림을 입력 칸에 채워도 되는가: 칸이 비었거나 그 제출 이후 바뀌지 않았을 때만이다.
 * 그 사이 다른 글을 쓰고 있으면 덮지 않는다.
 */
export function canRestoreInto(current: Composer, last: Composer | null = submission): boolean {
  if (composerEmpty(current)) return true;
  return last !== null && current.prompt === last.prompt && current.files.join() === last.files.join();
}

export const composerEmpty = (c: Composer): boolean => c.prompt.trim() === '' && c.files.length === 0;

/** 잠금(locked)이 풀리면 한 번 run을 부른다. 이미 풀려 있으면 바로(다음 마이크로태스크에). 그 잠금을 끝내는 쪽의 마무리가 먼저 끝난 뒤에 돈다. */
export function whenFree(locked: () => boolean, run: () => void): void {
  createRoot((dispose) => {
    createEffect(() => {
      if (locked()) return;
      dispose();
      queueMicrotask(run);
    });
  });
}

/** 지켜보는 동안 true. 같은 첫 지시를 다시 보내지 못하게 보내기 단추를 막는 데 쓴다. */
const [watching, setWatching] = createSignal(false);
export { watching };

/** 탭이 { sessionId }가 되면 onCreated를 부르고, 탭이 사라지면 아무것도 하지 않고 끝낸다. */
export function watchCreate(tabId: string, onCreated: () => void): void {
  createRoot((dispose) => {
    setWatching(true);
    createEffect(() => {
      const now = createState(allTabs(state.workspaces), tabId);
      if (now === 'pending') return;
      setWatching(false);
      if (now === 'created') onCreated();
      dispose();
    });
  });
}
