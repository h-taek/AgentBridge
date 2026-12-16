// 윗단 탭바(spec/02 6.1절, 목업 01·02 .tbar): 맨 앞 홈 탭(아이콘만), 워크스페이스마다 탭 하나(Chrome형).
// 나란히 띄운 두 워크스페이스는 한 묶음(.pair)으로 붙는다. 빈 자리는 창 끌기 자리다.
import { For, Show } from 'solid-js';
import { t } from '../i18n';
import { openMenu } from '../overlays';
import { focusWorkspace, setCenter, setLeft, setRightPanel, setSideBySide, state } from '../state/store';
import { Icon } from '../ui/icons';
import type { WorkspaceView } from '../state/model';
import { copyText, pickWorkspaceFolder, requestCloseWorkspaces, revealInFinder } from './actions';

export function TabBar() {
  // 탭바에 그릴 단위: 홀로 선 워크스페이스 하나, 또는 나란히 띄운 둘.
  const units = () => {
    const pair = state.sideBySide;
    const out: WorkspaceView[][] = [];
    for (const w of state.workspaces) {
      if (pair && w.path === pair[1]) continue;
      if (pair && w.path === pair[0]) out.push(state.workspaces.filter((x) => x.path === pair[0] || x.path === pair[1]));
      else out.push([w]);
    }
    return out;
  };
  const onTabs = () => state.center === 'tabs';
  return (
    <div class="tbar" classList={{ noleft: !state.left.open }} data-probe="shell.tabbar" data-tauri-drag-region>
      <Show when={!state.left.open}>
        <button type="button" class="ib tool" title={t('shell.left.toggle')} onClick={() => setLeft({ open: true })}>
          <Icon name="sidebar" />
        </button>
      </Show>
      <button
        type="button"
        class="wtab home"
        classList={{ on: state.center === 'home' }}
        title={t('shell.tabbar.home')}
        data-probe="shell.tabbar.home"
        onClick={() => setCenter('home')}
      >
        <Icon name="home" />
      </button>
      <For each={units()}>
        {(unit) =>
          unit.length === 2 ? (
            <div class="pair" classList={{ off: !(onTabs() && unit.some((w) => w.path === state.focusPath)) }} data-probe="shell.tabbar.pair">
              <WorkspaceTab w={unit[0]} inPair />
              <span class="join">
                <Icon name="split" size={14} />
              </span>
              <WorkspaceTab w={unit[1]} inPair />
            </div>
          ) : (
            <WorkspaceTab w={unit[0]} />
          )
        }
      </For>
      <button type="button" class="ib tool" title={t('shell.tabbar.openWorkspace')} onClick={() => void pickWorkspaceFolder()}>
        <Icon name="plus" />
      </button>
      <span class="sp" data-tauri-drag-region />
      <Show when={!state.rightPanel.open}>
        <button type="button" class="ib tool" title={t('shell.tabbar.openRight')} onClick={() => setRightPanel({ open: true })}>
          <Icon name="panel-r" />
        </button>
      </Show>
    </div>
  );
}

function WorkspaceTab(props: { w: WorkspaceView; inPair?: boolean }) {
  const focused = () => state.center === 'tabs' && state.focusPath === props.w.path;
  const onContext = async (e: MouseEvent) => {
    e.preventDefault();
    const paths = state.workspaces.map((w) => w.path);
    const i = paths.indexOf(props.w.path);
    const picked = await openMenu(new DOMRect(e.clientX, e.clientY, 0, 0), [
      { id: 'close', label: t('shell.menu.close'), keybinding: '⇧⌘W' },
      { id: 'others', label: t('shell.menu.closeOthers'), disabled: paths.length < 2 },
      { id: 'right', label: t('shell.menu.closeRight'), disabled: i === paths.length - 1 },
      { separator: true },
      { id: 'split', label: t('shell.menu.openSplit'), disabled: paths.length < 2 },
      { separator: true },
      { id: 'reveal', label: t('shell.menu.reveal') },
      { id: 'copy', label: t('shell.menu.copyPath') },
    ]);
    switch (picked) {
      case 'close':
        return void requestCloseWorkspaces([props.w.path]);
      case 'others':
        return void requestCloseWorkspaces(paths.filter((p) => p !== props.w.path));
      case 'right':
        return void requestCloseWorkspaces(paths.slice(i + 1));
      case 'split': {
        // 이 탭을 초점 워크스페이스 옆에 띄운다. 이 탭이 초점이면 이웃(오른쪽, 끝이면 왼쪽)과 띄운다.
        const base = state.focusPath && state.focusPath !== props.w.path ? state.focusPath : props.w.path;
        const other = base === props.w.path ? (paths[i + 1] ?? paths[i - 1]) : props.w.path;
        return setSideBySide(base, other);
      }
      case 'reveal':
        return void revealInFinder(props.w.path);
      case 'copy':
        return void copyText(props.w.path);
    }
  };
  return (
    <div
      class="wtab"
      classList={{ on: !props.inPair && focused(), focus: !!props.inPair && focused() }}
      role="tab"
      aria-selected={focused()}
      title={props.w.path}
      data-probe="shell.tabbar.tab"
      onClick={() => focusWorkspace(props.w.path)}
      onContextMenu={(e) => void onContext(e)}
    >
      <span class="nm">{props.w.title}</span>
      <span class="sp" />
      <button
        type="button"
        class="x"
        aria-label={t('shell.menu.close')}
        onClick={(e) => {
          e.stopPropagation();
          void requestCloseWorkspaces([props.w.path]);
        }}
      >
        <Icon name="x" size={14} />
      </button>
    </div>
  );
}
