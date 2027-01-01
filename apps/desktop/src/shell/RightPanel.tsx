// 오른쪽 패널(spec/02 6.1절, 목업 01 .right): 창 맨 위부터 바닥까지. 머리의 아이콘 탭으로 '파일 | Git | GitHub'를 오간다.
// 셋 다 초점 워크스페이스를 따라간다. 쪽마다의 몸은 panels/ 등록부(D4·D6·D7)가 채운다. 왼쪽 가장자리를 끌어 폭을 바꾼다.
import { For, Show } from 'solid-js';
import { Dynamic } from 'solid-js/web';
import { t } from '../i18n';
import { sessionIdOf } from '../state/actions';
import { resizeRight, setRightPanel, state } from '../state/store';
import { getPanel, type PanelId } from '../panels/registry';
import { Icon } from '../ui/icons';
import { dragWithPointer } from './drag';
import { WindowControls } from './WindowControls';

const SIDES: { id: PanelId; icon: string; label: string; size: number }[] = [
  { id: 'files', icon: 'files', label: 'shell.right.files', size: 17 },
  { id: 'git', icon: 'git', label: 'shell.right.git', size: 17 },
  { id: 'github', icon: 'github', label: 'shell.right.github', size: 15 },
];

/** 패널이 따라갈 폴더: 초점 탭이 다른 폴더(격리 서브의 worktree)에서 도는 세션이면 그 폴더. */
function panelCwd(path: string): string {
  const w = state.workspaces.find((x) => x.path === path);
  const g = w?.groups[w.focusGroupId];
  const tab = g?.tabs.find((x) => x.id === g.activeTabId);
  const id = tab ? sessionIdOf(tab) : null;
  const item = id ? state.sessions[path]?.find((s) => s.sessionId === id) : undefined;
  return item?.cwd ?? path;
}

/**
 * 쪽마다 따라갈 폴더. 파일 쪽은 새 세션 화면에서 고른 폴더를 따른다 — 열린 워크스페이스가 아니어도(그때는 미리 보기 트리, 목업 03).
 */
function sideContext(side: PanelId): { workspacePath: string; cwd: string } | null {
  if (side === 'files' && state.center === 'new-session' && state.newSessionFolder) {
    return { workspacePath: state.newSessionFolder, cwd: state.newSessionFolder };
  }
  const ws = state.focusPath;
  return ws ? { workspacePath: ws, cwd: panelCwd(ws) } : null;
}

export function RightPanel() {
  const ctx = () => sideContext(state.rightPanel.side);
  const panel = () => getPanel(state.rightPanel.side);
  const startResize = (e: PointerEvent) => {
    const start = e.clientX;
    const width = state.rightPanel.width;
    dragWithPointer(e, (ev) => resizeRight(width + (start - ev.clientX)));
  };
  return (
    <aside class="right" style={{ width: `${state.rightPanel.width}px` }} data-probe="shell.right">
      <div class="resize" onPointerDown={startResize} />
      <div class="rh" data-probe="shell.right.head" data-tauri-drag-region>
        <WindowControls />
        <div class="right-tabs" data-tauri-drag-region>
          <For each={SIDES}>
            {(side) => (
              <button
                type="button"
                class="rt"
                classList={{ on: state.rightPanel.side === side.id }}
                title={t(side.label)}
                data-probe={`shell.right.${side.id}`}
                onClick={() => setRightPanel({ side: side.id })}
              >
                <span class="ri">
                  <Icon name={side.icon} size={side.size} />
                  <Show when={sideContext(side.id) && getPanel(side.id)?.badge?.(sideContext(side.id)!)}>
                    {(n) => <span class="rc">{n()}</span>}
                  </Show>
                </span>
              </button>
            )}
          </For>
          <span class="sp" data-tauri-drag-region />
          <button type="button" class="ib" title={t('shell.right.close')} onClick={() => setRightPanel({ open: false })}>
            <Icon name="panel-r" />
          </button>
        </div>
      </div>
      <div class="rbody">
        <Show when={ctx() && panel()}>
          <Dynamic component={panel()!.Body} workspacePath={ctx()!.workspacePath} cwd={ctx()!.cwd} />
        </Show>
      </div>
      <Show when={state.rightPanel.side === 'files'}>
        <div class="rfoot" data-probe="shell.right.foot">
          <Show when={ctx() && panel()?.Foot}>
            <Dynamic component={panel()!.Foot!} workspacePath={ctx()!.workspacePath} cwd={ctx()!.cwd} />
          </Show>
        </div>
      </Show>
    </aside>
  );
}
