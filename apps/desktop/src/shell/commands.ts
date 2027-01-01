// 공통 틀의 명령과 단축키(spec/02 6.8절 표). ⌘K(검색)는 검색 창(D4)이 'search.open'으로 등록한다.
import { deviceOf } from '../core/ref';
import { graphEnabled } from '../core/switches';
import { registerCommand } from '../commands/registry';
import { activePath, focusedView, pendingSplitShown, visibleWorkspaces } from '../state/actions';
import {
  closeWindow,
  openContext,
  openNewSession,
  refreshAllSessions,
  setCenter,
  setLeft,
  closeSplit,
  openSplit,
  setGroupLocked,
  splitGroup,
  startSession,
  state,
  stepWorkspace,
} from '../state/store';
import { pickWorkspaceFolder, reloadWindow, requestCloseTabs, requestCloseWorkspaces } from './actions';
import { refreshUsage } from './UsageStrip';
import { stepZoom } from './zoom';

/** 초점이 있는 창이 보고 있는 자리. 새 창이면 그 창의 칸들이다. */
const focused = () => focusedView(state);
/** 패널 · 윗단 탭 · 나란히 보기처럼 메인 창에만 있는 것의 명령은 메인 창에서만 받는다. */
const inMain = () => state.focusWindow === null;
const focusedGroup = () => {
  const w = focused();
  return w ? w.groups[w.focusGroupId] : undefined;
};
const onTabs = () => (!inMain() || state.center === 'tabs') && focused() !== undefined;

registerCommand({
  id: 'shell.newSession',
  titleKey: 'shell.cmd.newSession',
  descKey: 'shell.cmd.newSession.desc',
  keybinding: 'Mod+N',
  passThroughOnWindowsTerminal: true,
  overWebPage: true,
  // 새 창에서 부르면 메인 창에 그 프로젝트로 연다.
  run: () => openNewSession(inMain() ? undefined : { workspacePath: activePath(state) ?? undefined }),
});

registerCommand({
  id: 'shell.settings',
  titleKey: 'shell.cmd.settings',
  descKey: 'shell.cmd.settings.desc',
  keybinding: 'Mod+,',
  overWebPage: true,
  run: () => setCenter('settings'),
});

registerCommand({
  id: 'shell.toggleSidebar',
  titleKey: 'shell.cmd.toggleSidebar',
  descKey: 'shell.cmd.toggleSidebar.desc',
  keybinding: 'Mod+B',
  passThroughOnWindowsTerminal: true,
  when: () => inMain() && state.center !== 'settings',
  run: () => setLeft({ open: !state.left.open }),
});

registerCommand({
  id: 'shell.newTerminal',
  titleKey: 'shell.cmd.newTerminal',
  descKey: 'shell.cmd.newTerminal.desc',
  keybinding: 'Ctrl+`',
  when: () => focused() !== undefined,
  run: () => void startSession(activePath(state)!, { shell: true }),
});

registerCommand({
  id: 'shell.closeTab',
  titleKey: 'shell.cmd.closeTab',
  descKey: 'shell.cmd.closeTab.desc',
  keybinding: 'Mod+W',
  overWebPage: true,
  when: () => onTabs() && !!focusedGroup()?.activeTabId,
  run: () => void requestCloseTabs([focusedGroup()!.activeTabId!]),
});

registerCommand({
  id: 'shell.closeWorkspace',
  titleKey: 'shell.cmd.closeWorkspace',
  descKey: 'shell.cmd.closeWorkspace.desc',
  keybinding: 'Shift+Mod+W',
  overWebPage: true,
  when: () => focused() !== undefined,
  // 새 창에서는 그 창만 닫는다. 남은 탭은 메인 창으로 돌아간다.
  run: () => (state.focusWindow === null ? void requestCloseWorkspaces([state.focusPath!]) : closeWindow(state.focusWindow)),
});

// 설정 화면은 탭바가 없어 받지 않는다(spec/02 6.1절).
const canStep = () => inMain() && state.center !== 'settings' && state.workspaces.length > 0;

registerCommand({
  id: 'shell.nextWorkspace',
  titleKey: 'shell.cmd.nextWorkspace',
  descKey: 'shell.cmd.nextWorkspace.desc',
  keybinding: 'Ctrl+Tab',
  overWebPage: true,
  when: canStep,
  run: () => stepWorkspace(1),
});

registerCommand({
  id: 'shell.prevWorkspace',
  titleKey: 'shell.cmd.prevWorkspace',
  descKey: 'shell.cmd.prevWorkspace.desc',
  keybinding: 'Shift+Ctrl+Tab',
  overWebPage: true,
  when: canStep,
  run: () => stepWorkspace(-1),
});

registerCommand({
  id: 'shell.splitRight',
  titleKey: 'shell.cmd.splitRight',
  descKey: 'shell.cmd.splitRight.desc',
  keybinding: 'Mod+\\',
  passThroughOnWindowsTerminal: true,
  when: onTabs,
  run: () => splitGroup(focused()!.focusGroupId, 'row'),
});

registerCommand({
  id: 'shell.lockGroup',
  titleKey: 'shell.cmd.lockGroup',
  descKey: 'shell.cmd.lockGroup.desc',
  when: onTabs,
  run: () => setGroupLocked(focused()!.focusGroupId, true),
});

registerCommand({
  id: 'shell.unlockGroup',
  titleKey: 'shell.cmd.unlockGroup',
  descKey: 'shell.cmd.unlockGroup.desc',
  when: onTabs,
  run: () => setGroupLocked(focused()!.focusGroupId, false),
});

registerCommand({
  id: 'shell.sideBySide',
  titleKey: 'shell.cmd.sideBySide',
  descKey: 'shell.cmd.sideBySide.desc',
  keybinding: 'Alt+Mod+\\',
  when: () => inMain() && state.focusPath !== null,
  run: () => {
    // 분할 보기(묶음이든 빈 옆자리든)를 보고 있으면 닫는다. 아니면 초점 워크스페이스를 한쪽에 두고 옆자리를 비운다(Chrome 분할 보기).
    const path = state.focusPath!;
    if (state.center === 'tabs' && (visibleWorkspaces(state).length >= 2 || pendingSplitShown(state))) return closeSplit();
    openSplit(path);
  },
});

registerCommand({
  id: 'shell.context',
  titleKey: 'shell.cmd.context',
  descKey: 'shell.cmd.context.desc',
  when: () => focused() !== undefined,
  run: () => openContext(activePath(state)!),
});

registerCommand({
  id: 'shell.memory',
  titleKey: 'shell.cmd.memory',
  descKey: 'shell.cmd.memory.desc',
  run: () => setCenter('memory'),
});

registerCommand({
  id: 'shell.graph',
  titleKey: 'shell.cmd.graph',
  descKey: 'shell.cmd.graph.desc',
  when: () => graphEnabled(deviceOf(state.focusPath)),
  run: () => setCenter('graph'),
});

registerCommand({
  id: 'shell.attachments',
  titleKey: 'shell.cmd.attachments',
  descKey: 'shell.cmd.attachments.desc',
  run: () => setCenter('attachments'),
});

registerCommand({
  id: 'shell.openWorkspace',
  titleKey: 'shell.cmd.openWorkspace',
  descKey: 'shell.cmd.openWorkspace.desc',
  run: () => pickWorkspaceFolder(),
});

registerCommand({
  id: 'shell.refresh',
  titleKey: 'shell.cmd.refresh',
  descKey: 'shell.cmd.refresh.desc',
  run: async () => {
    await Promise.all([refreshAllSessions(), refreshUsage()]);
  },
});

// 화면 배율(웹 브라우저와 같은 키). 설정 화면에서도 쓴다.
registerCommand({
  id: 'shell.zoomIn',
  titleKey: 'shell.cmd.zoomIn',
  descKey: 'shell.cmd.zoomIn.desc',
  keybinding: 'Mod+=',
  run: () => void stepZoom(1).catch(() => undefined),
});

registerCommand({
  id: 'shell.zoomOut',
  titleKey: 'shell.cmd.zoomOut',
  descKey: 'shell.cmd.zoomOut.desc',
  keybinding: 'Mod+-',
  run: () => void stepZoom(-1).catch(() => undefined),
});

registerCommand({
  id: 'shell.zoomReset',
  titleKey: 'shell.cmd.zoomReset',
  descKey: 'shell.cmd.zoomReset.desc',
  keybinding: 'Mod+0',
  run: () => void stepZoom(0).catch(() => undefined),
});

// VS Code 'Reload Window'처럼 단축키 없이 ⌘K 명령으로만 부른다.
registerCommand({
  id: 'shell.reloadWindow',
  titleKey: 'shell.cmd.reloadWindow',
  descKey: 'shell.cmd.reloadWindow.desc',
  run: () => void reloadWindow(),
});
