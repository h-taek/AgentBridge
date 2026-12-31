// 페이지가 여는 새 창(`window.open`, `target=_blank`)을 원래 탭이 있는 칸의 새 탭으로 연다(spec/02 6.3절). 웹뷰는 백엔드가 이미 만들어
// 원래 페이지와 이어 두었고(src-tauri/src/browser/popup.rs), 여기서는 그 id의 탭을 두어 몸체가 웹뷰를 넘겨받게 한다.
import { findTab, focusedView } from '../../state/actions';
import { closeTab, focusTab, openTab, state } from '../../state/store';
import * as api from './api';
import type { BrowserTabData } from './Body';
import { viewerFile } from './FileViewer';
import { grantOpened } from './agent/owners';
import { holderOf } from './agent/session';

/** 새 창으로 연 탭 → 그것을 연 탭. */
const openers = new Map<string, string>();
/** 링크를 눌러 연 탭. 원래 페이지와 주고받지 않는다. */
const links = new Set<string>();

function isFocused(tabId: string): boolean {
  const v = focusedView(state);
  if (!v || (state.focusWindow === null && state.center !== 'tabs')) return false;
  return v.groups[v.focusGroupId]?.activeTabId === tabId;
}

/** 사용자가 보고 있던 탭이 연 것만 앞에 보인다. 에이전트가 쓰는 탭이 연 것은 그 에이전트의 탭이고 뒤에 둔다. */
function opened(opener: string, id: string, link: boolean): void {
  const place = findTab(state, opener);
  if (!place) {
    void api.close(id).catch(() => undefined);
    return;
  }
  openers.set(id, opener);
  if (link) links.add(id);
  api.markBorn(id);
  const holder = holderOf(opener);
  if (holder) grantOpened(id, holder);
  const data: BrowserTabData = { address: '' };
  openTab(place.path, { id, kind: 'browser', title: '', data }, { groupId: place.groupId, after: opener, focus: !holder && isFocused(opener) });
}

/** 페이지가 스스로 닫았다. 보고 있던 탭이면 연 탭으로 돌아간다. */
function closed(id: string): void {
  const opener = openers.get(id);
  if (opener === undefined) return;
  const focused = isFocused(id);
  openers.delete(id);
  closeTab(id, opener);
  if (focused) focusTab(opener);
}

/** 워크스페이스 HTML의 링크가 새 탭으로 연 페이지가 워크스페이스 파일이면 그 경로. 그 탭은 파일을 연 탭이 되어 원래 탭과 따로 산다. */
export async function linkedFile(id: string, url: string): Promise<string | null> {
  const file = links.has(id) ? await viewerFile(openers.get(id)!, url) : null;
  if (file !== null) {
    links.delete(id);
    openers.delete(id);
  }
  return file;
}

export function startPopups(): void {
  api.onAnyEvent((e) => {
    if (e.type === 'popup') opened(e.id, e.popup, e.link);
    else if (e.type === 'closed') closed(e.id);
  });
}
