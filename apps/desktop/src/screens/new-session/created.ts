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

/** 앞서 없던 탭 중 아직 만들어지지 않은 세션 탭(제출로 생긴 탭). 없으면 null. */
export function newPendingTab(before: ReadonlySet<string>, tabs: readonly Tab[]): Tab | null {
  return tabs.find((t) => !before.has(t.id) && createState([t], t.id) === 'pending') ?? null;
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
