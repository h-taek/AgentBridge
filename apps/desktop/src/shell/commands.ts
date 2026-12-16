// 공통 틀의 명령과 단축키(spec/02 6.8절 표). ⌘K(검색)는 검색 창(D4)이 'search.open'으로 등록한다.
import { registerCommand } from '../commands/registry';
import { findWorkspace, visibleWorkspaces } from '../state/actions';
import {
  openContext,
  openNewSession,
  refreshAllSessions,
  setCenter,
  setLeft,
  setSideBySide,
  splitGroup,
  startSession,
  state,
} from '../state/store';
import { pickWorkspaceFolder, requestCloseTabs, requestCloseWorkspaces } from './actions';
import { refreshUsage } from './UsageStrip';

const focused = () => findWorkspace(state, state.focusPath);
const focusedGroup = () => {
  const w = focused();
  return w ? w.groups[w.focusGroupId] : undefined;
};
const onTabs = () => state.center === 'tabs' && focused() !== undefined;

registerCommand({
  id: 'shell.newSession',
  titleKey: 'shell.cmd.newSession',
  descKey: 'shell.cmd.newSession.desc',
  keybinding: 'Cmd+N',
  run: () => openNewSession(),
});

registerCommand({
  id: 'shell.settings',
  titleKey: 'shell.cmd.settings',
  descKey: 'shell.cmd.settings.desc',
  keybinding: 'Cmd+,',
  run: () => setCenter('settings'),
});

registerCommand({
  id: 'shell.toggleSidebar',
  titleKey: 'shell.cmd.toggleSidebar',
  descKey: 'shell.cmd.toggleSidebar.desc',
  keybinding: 'Cmd+B',
  when: () => state.center !== 'settings',
  run: () => setLeft({ open: !state.left.open }),
});

registerCommand({
  id: 'shell.newTerminal',
  titleKey: 'shell.cmd.newTerminal',
  descKey: 'shell.cmd.newTerminal.desc',
  keybinding: 'Ctrl+`',
  when: () => focused() !== undefined,
  run: () => startSession(state.focusPath!, { shell: true }),
});

registerCommand({
  id: 'shell.closeTab',
  titleKey: 'shell.cmd.closeTab',
  descKey: 'shell.cmd.closeTab.desc',
  keybinding: 'Cmd+W',
  when: () => onTabs() && !!focusedGroup()?.activeTabId,
  run: () => void requestCloseTabs([focusedGroup()!.activeTabId!]),
});

registerCommand({
  id: 'shell.closeWorkspace',
  titleKey: 'shell.cmd.closeWorkspace',
  descKey: 'shell.cmd.closeWorkspace.desc',
  keybinding: 'Shift+Cmd+W',
  when: () => focused() !== undefined && state.center !== 'settings',
  run: () => void requestCloseWorkspaces([state.focusPath!]),
});

registerCommand({
  id: 'shell.splitRight',
  titleKey: 'shell.cmd.splitRight',
  descKey: 'shell.cmd.splitRight.desc',
  keybinding: 'Cmd+\\',
  when: onTabs,
  run: () => splitGroup(focused()!.focusGroupId, 'row'),
});

registerCommand({
  id: 'shell.sideBySide',
  titleKey: 'shell.cmd.sideBySide',
  descKey: 'shell.cmd.sideBySide.desc',
  keybinding: 'Alt+Cmd+\\',
  when: () => state.workspaces.length >= 2 && state.focusPath !== null,
  run: () => {
    // 이미 나란히 보고 있으면 푼다. 아니면 초점 워크스페이스와 그 오른쪽(끝이면 왼쪽) 탭을 나란히 띄운다.
    const path = state.focusPath!;
    if (state.center === 'tabs' && visibleWorkspaces(state).length === 2) return setSideBySide(path, null);
    const paths = state.workspaces.map((w) => w.path);
    const i = paths.indexOf(path);
    setSideBySide(path, paths[i + 1] ?? paths[i - 1]);
  },
});

registerCommand({
  id: 'shell.context',
  titleKey: 'shell.cmd.context',
  descKey: 'shell.cmd.context.desc',
  when: () => focused() !== undefined,
  run: () => openContext(state.focusPath!),
});

registerCommand({
  id: 'shell.memory',
  titleKey: 'shell.cmd.memory',
  descKey: 'shell.cmd.memory.desc',
  run: () => setCenter('memory'),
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
