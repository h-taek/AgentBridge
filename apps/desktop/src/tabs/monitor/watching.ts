// 모니터 탭이 열린 워크스페이스를 core에 알린다(spec/02 6.9절). core는 연 화면이 있는 동안만 그 워크스페이스의 갱신
// 명령을 돌린다. 탭 몸체가 아니라 창 상태로 본다: 다른 탭에 가려져 한 번도 그려지지 않은 탭도, 앱을 다시 열어 되살아난
// 탭도 열린 것이다. 탭을 닫거나 그 워크스페이스의 윗단 탭을 닫으면 닫기를 보낸다. core에 다시 붙으면(새 화면 연결) 열린
// 것을 모두 다시 보낸다. core는 한 화면의 같은 열기를 한 번으로 센다.
import { createEffect, createRoot, on } from 'solid-js';
import { onReady, request } from '../../core/client';
import type { AppState } from '../../state/model';
import { state } from '../../state/store';

/** 모니터 탭이 하나라도 열린 워크스페이스 id(정렬). id가 아직 없는 워크스페이스는 뺀다. */
export function monitoredWorkspaces(s: AppState): string[] {
  const ids = new Set<string>();
  for (const w of s.workspaces) {
    if (w.workspaceId === null) continue;
    if (Object.values(w.groups).some((g) => g.tabs.some((t) => t.kind === 'monitor'))) ids.add(w.workspaceId);
  }
  return [...ids].sort();
}

export function startMonitorWatching(): () => void {
  return createRoot((dispose) => {
    let sent = new Set<string>();
    const send = (method: 'monitor.open' | 'monitor.close', workspaceId: string) =>
      void request(method, { workspaceId }).catch(() => undefined);
    const sync = (want: string[]) => {
      const next = new Set(want);
      for (const id of next) if (!sent.has(id)) send('monitor.open', id);
      for (const id of sent) if (!next.has(id)) send('monitor.close', id);
      sent = next;
    };
    createEffect(on(() => monitoredWorkspaces(state).join('\n'), () => sync(monitoredWorkspaces(state))));
    const off = onReady(() => {
      sent = new Set();
      sync(monitoredWorkspaces(state));
    });
    return () => {
      off();
      for (const id of sent) send('monitor.close', id);
      dispose();
    };
  });
}
