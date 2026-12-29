// 브라우저 탭을 여는 길. 탭 종류 모듈 밖(편집기 머리 줄 단추·검색 창 명령)이 쓴다. 상태 동작은 store의 openTab이다.
import { pathOf } from '../../core/ref';
import { newId } from '../../state/actions';
import { focusTab, openTab, state } from '../../state/store';
import type { BrowserTabData } from './Body';

/** 그 워크스페이스에서 이 주소를 연 브라우저 탭. */
function findOpen(workspacePath: string, address: string): string | null {
  const w = state.workspaces.find((v) => v.path === workspacePath);
  for (const g of Object.values(w?.groups ?? {})) {
    const tab = g.tabs.find((v) => v.kind === 'browser' && (v.data as BrowserTabData).address === address);
    if (tab) return tab.id;
  }
  return null;
}

/** 새 브라우저 탭(주소 칸이 비어 있다). */
export function openBrowserTab(workspacePath: string, address = '', groupId?: string): void {
  openTab(workspacePath, { id: newId('t'), kind: 'browser', title: '', data: { address } satisfies BrowserTabData }, { groupId });
}

/** 워크스페이스 HTML을 브라우저 탭으로 연다. 같은 파일을 연 탭이 있으면 그리로 간다(spec/02 5.2절). */
export function openFileInBrowser(workspacePath: string, file: string): void {
  const address = pathOf(file);
  const open = findOpen(workspacePath, address);
  if (open) focusTab(open);
  else openBrowserTab(workspacePath, address);
}

/** 에이전트의 `browser open`: 초점을 옮기지 않고 잠기지 않은 칸에 새 탭을 연다. */
export function openAgentTab(workspacePath: string, address: string): string {
  const id = newId('t');
  openTab(workspacePath, { id, kind: 'browser', title: '', data: { address } satisfies BrowserTabData }, { focus: false });
  return id;
}
