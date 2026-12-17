// 윗단 탭바(spec/02 6.1절, 목업 01·02 .tbar): 맨 앞 홈 탭(아이콘만), 워크스페이스마다 탭 하나(Chrome형).
// 나란히 띄운 두 워크스페이스는 한 묶음(.pair)으로 붙는다. 빈 자리는 창 끌기 자리다.
// 워크스페이스 탭이 많으면 탭 줄이 가로로 스크롤되고 초점 탭이 보이게 옮겨진다. 탭은 경로로 묶는다.
// 키보드: 워크스페이스 탭은 Tab으로 닿고 ←→로 옆 탭으로 옮겨 연다. Enter/Space로 열고 Shift+F10·메뉴 키로 우클릭 메뉴.
import { For, Show, createEffect, createMemo, on } from 'solid-js';
import { t } from '../i18n';
import { openMenu } from '../overlays';
import { findWorkspace } from '../state/actions';
import { focusWorkspace, setCenter, setLeft, setRightPanel, setSideBySide, state } from '../state/store';
import { Icon } from '../ui/icons';
import { copyText, pickWorkspaceFolder, requestCloseWorkspaces, revealInFinder } from './actions';

const SEP = '\u0000';

export function TabBar() {
  let strip!: HTMLDivElement;
  // 탭바에 그릴 단위: 홀로 선 워크스페이스 하나, 또는 나란히 띄운 둘. 경로로 이은 글을 키로 쓴다.
  const units = createMemo(
    () => {
      const pair = state.sideBySide;
      const out: string[] = [];
      for (const w of state.workspaces) {
        if (pair && w.path === pair[1]) continue;
        out.push(pair && w.path === pair[0] ? `${pair[0]}${SEP}${pair[1]}` : w.path);
      }
      return out;
    },
    undefined,
    { equals: (a, b) => a.length === b.length && a.every((x, i) => x === b[i]) },
  );
  const onTabs = () => state.center === 'tabs';
  // 키보드 초점이 탭 줄에 있었는가. 묶음이 바뀌어 초점을 쥔 탭 요소가 새로 만들어지면 초점 워크스페이스 탭으로 돌려준다.
  let hadFocus = false;
  createEffect(
    on(units, () => {
      queueMicrotask(() => {
        const lost = !document.activeElement || document.activeElement === document.body;
        if (!hadFocus || !lost || !state.focusPath) return;
        strip.querySelector<HTMLElement>(`[data-path="${CSS.escape(state.focusPath)}"]`)?.focus();
      });
    }, { defer: true }),
  );
  createEffect(() => {
    const path = state.focusPath;
    if (!path || !onTabs()) return;
    queueMicrotask(() => strip.querySelector<HTMLElement>(`[data-path="${CSS.escape(path)}"]`)?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' }));
  });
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
      <div
        ref={strip}
        class="wtabs"
        role="tablist"
        onFocusIn={() => (hadFocus = true)}
        onFocusOut={(e) => {
          // 탭 요소가 사라져 초점을 잃는 때(relatedTarget 없음)는 그대로 둔다.
          if (e.relatedTarget && !strip.contains(e.relatedTarget as Node)) hadFocus = false;
        }}
        onWheel={(e) => {
          if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) strip.scrollLeft += e.deltaY;
        }}
      >
        <For each={units()}>
          {(unit) => {
            const [a, b] = unit.split(SEP);
            return b !== undefined ? (
              <div class="pair" classList={{ off: !(onTabs() && (state.focusPath === a || state.focusPath === b)) }} data-probe="shell.tabbar.pair">
                <WorkspaceTab path={a} inPair />
                <span class="join">
                  <Icon name="split" size={14} />
                </span>
                <WorkspaceTab path={b} inPair />
              </div>
            ) : (
              <WorkspaceTab path={a} />
            );
          }}
        </For>
      </div>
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

async function workspaceMenu(path: string, anchor: DOMRect): Promise<void> {
  const paths = state.workspaces.map((w) => w.path);
  const i = paths.indexOf(path);
  const picked = await openMenu(anchor, [
    { id: 'close', label: t('shell.menu.close'), keybinding: '⇧⌘W' },
    { id: 'others', label: t('shell.menu.closeOthers'), disabled: paths.length < 2 },
    { id: 'right', label: t('shell.menu.closeRight'), disabled: i === paths.length - 1 },
    { separator: true },
    { id: 'split', label: t('shell.menu.openSplit'), disabled: paths.length < 2 },
    { separator: true },
    { id: 'reveal', label: t('shell.menu.reveal') },
    { id: 'copy', label: t('shell.menu.copyPath') },
  ], { probe: 'overlay.rc-wtab' });
  switch (picked) {
    case 'close':
      return void requestCloseWorkspaces([path]);
    case 'others':
      return void requestCloseWorkspaces(paths.filter((p) => p !== path));
    case 'right':
      return void requestCloseWorkspaces(paths.slice(i + 1));
    case 'split': {
      // 이 탭을 초점 워크스페이스 옆에 띄운다. 이 탭이 초점이면 이웃(오른쪽, 끝이면 왼쪽)과 띄운다.
      const base = state.focusPath && state.focusPath !== path ? state.focusPath : path;
      const other = base === path ? (paths[i + 1] ?? paths[i - 1]) : path;
      return setSideBySide(base, other);
    }
    case 'reveal':
      return void revealInFinder(path);
    case 'copy':
      return void copyText(path);
  }
}

function WorkspaceTab(props: { path: string; inPair?: boolean }) {
  const w = () => findWorkspace(state, props.path);
  const focused = () => state.center === 'tabs' && state.focusPath === props.path;
  // 초점 워크스페이스 탭(없으면 첫 탭)만 Tab 순서에 든다.
  const tabbable = () => state.focusPath === props.path || (state.focusPath === null && state.workspaces[0]?.path === props.path);
  const onKey = (e: KeyboardEvent) => {
    if (e.target !== e.currentTarget) return;
    const el = e.currentTarget as HTMLElement;
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      focusWorkspace(props.path);
    } else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
      e.preventDefault();
      const tabs = [...(el.closest('.wtabs')?.querySelectorAll<HTMLElement>('.wtab[data-path]') ?? [])];
      const next = tabs[tabs.indexOf(el) + (e.key === 'ArrowRight' ? 1 : -1)];
      if (next?.dataset.path) {
        focusWorkspace(next.dataset.path);
        next.focus();
      }
    } else if (e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)) {
      e.preventDefault();
      void workspaceMenu(props.path, el.getBoundingClientRect());
    }
  };
  return (
    <div
      class="wtab"
      classList={{ on: !props.inPair && focused(), focus: !!props.inPair && focused() }}
      role="tab"
      tabindex={tabbable() ? 0 : -1}
      aria-selected={focused()}
      title={props.path}
      data-probe="shell.tabbar.tab"
      data-path={props.path}
      onClick={() => focusWorkspace(props.path)}
      onKeyDown={onKey}
      onContextMenu={(e) => {
        e.preventDefault();
        void workspaceMenu(props.path, new DOMRect(e.clientX, e.clientY, 0, 0));
      }}
    >
      <span class="nm">{w()?.title}</span>
      <span class="sp" />
      <button
        type="button"
        class="x"
        tabindex={-1}
        aria-label={t('shell.menu.close')}
        onClick={(e) => {
          e.stopPropagation();
          void requestCloseWorkspaces([props.path]);
        }}
      >
        <Icon name="x" size={14} />
      </button>
    </div>
  );
}
