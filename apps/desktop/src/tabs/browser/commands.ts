// 브라우저 탭의 명령(계획 3.7절). 검색 창의 '명령' 묶음에서 새 브라우저 탭을 연다.
// 페이지 배율(spec/02 6.3절)은 웹 페이지에 초점이 있을 때 ⌘= · ⌘− · ⌘0으로 부른다(앱 화면에서는 같은 키가 앱 배율이다).
import { registerCommand } from '../../commands/registry';
import { findWorkspace } from '../../state/actions';
import { state } from '../../state/store';
import { openBrowserTab } from './open';
import { siteOf, stepSiteZoom, VIEWER_SITE } from './siteZoom';
import { isFileAddress } from './address';

/** 초점 칸에서 보고 있는 브라우저 탭 페이지의 사이트. 웹 페이지를 누르면 그 탭으로 초점이 온다. */
function focusedSite(): string | null {
  const w = findWorkspace(state, state.focusPath);
  const g = w?.groups[w.focusGroupId];
  const tab = g?.tabs.find((x) => x.id === g.activeTabId);
  if (tab?.kind !== 'browser') return null;
  const address = (tab.data as { address?: string }).address;
  return address && isFileAddress(address) ? VIEWER_SITE : siteOf(address);
}

registerCommand({
  id: 'browser.zoomIn',
  titleKey: 'browser.cmd.zoomIn',
  descKey: 'browser.cmd.zoomIn.desc',
  webPageKeybinding: 'Cmd+=',
  when: () => focusedSite() !== null,
  run: () => stepSiteZoom(focusedSite()!, 1),
});

registerCommand({
  id: 'browser.zoomOut',
  titleKey: 'browser.cmd.zoomOut',
  descKey: 'browser.cmd.zoomOut.desc',
  webPageKeybinding: 'Cmd+-',
  when: () => focusedSite() !== null,
  run: () => stepSiteZoom(focusedSite()!, -1),
});

registerCommand({
  id: 'browser.zoomReset',
  titleKey: 'browser.cmd.zoomReset',
  descKey: 'browser.cmd.zoomReset.desc',
  webPageKeybinding: 'Cmd+0',
  when: () => focusedSite() !== null,
  run: () => stepSiteZoom(focusedSite()!, 0),
});

registerCommand({
  id: 'browser.open',
  titleKey: 'browser.cmd.open',
  descKey: 'browser.cmd.open.desc',
  when: () => state.focusPath !== null,
  run: (groupId) => openBrowserTab(state.focusPath!, '', groupId),
});
