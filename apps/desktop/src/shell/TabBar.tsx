import { commandKeyLabel } from '../commands/registry';
import { WindowControls } from './WindowControls';
// 윗단 탭바(spec/02 6.1절, 목업 01·02 .tbar): 맨 앞 홈 탭(아이콘만), 워크스페이스마다 탭 하나(Chrome형).
// 나란히 띄운 워크스페이스(둘 이상)는 한 묶음(.pair)으로 붙는다. 빈 자리는 창 끌기 자리다.
// 워크스페이스 탭이 많으면 탭 줄이 가로로 스크롤되고 초점 탭이 보이게 옮겨진다. 탭은 경로로 묶는다.
// 키보드: 워크스페이스 탭은 Tab으로 닿고 ←→로 옆 탭으로 옮겨 연다. Enter/Space로 열고 Shift+F10·메뉴 키로 우클릭 메뉴.
import { For, Show, createEffect, createMemo, on } from 'solid-js';
import { unwrap } from 'solid-js/store';
import { t } from '../i18n';
import { openMenu } from '../overlays';
import { dropWorkspace as dropWorkspaceAction, findWorkspace } from '../state/actions';
import { focusWorkspace, setCenter, setLeft, setRightPanel, state, closeSplit, moveWorkspace, dropWorkspace } from '../state/store';
import { Icon } from '../ui/icons';
import { copyText, pickWorkspaceFolder, requestCloseWorkspaces, revealInFinder } from './actions';
import { displayPath, deviceOf, LOCAL } from '../core/ref';
import { HostMark } from '../ui/HostMark';
import { workspaceName } from './scratchpad';

const SEP = '\u0000';

export function TabBar() {
  let strip!: HTMLDivElement;
  // 탭바에 그릴 단위: 홀로 선 워크스페이스 하나, 또는 나란히 띄운 묶음. 경로로 이은 글을 키로 쓴다.
  const units = createMemo(
    () => {
      const group = state.sideBySide;
      const out: string[] = [];
      for (const w of state.workspaces) {
        if (group?.includes(w.path)) {
          if (w.path === group[0]) out.push(group.join(SEP));
          continue;
        }
        // 옆자리가 빈 분할 보기는 빈 짝으로 그린다.
        out.push(state.splitPending === w.path ? `${w.path}${SEP}` : w.path);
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
        <button type="button" class="ib tool tl-toggle" title={t('shell.left.toggle')} onClick={() => setLeft({ open: true })}>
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
            const members = unit.split(SEP);
            return members.length > 1 ? (
              <div class="pair" classList={{ off: !(onTabs() && members.includes(state.focusPath ?? '')) }} data-probe="shell.tabbar.pair">
                <For each={members}>
                  {(p) => (
                    <Show when={p !== ''} fallback={<span class="wtab empty" data-probe="shell.tabbar.empty" />}>
                      <WorkspaceTab path={p} inPair />
                    </Show>
                  )}
                </For>
              </div>
            ) : (
              <WorkspaceTab path={members[0]} />
            );
          }}
        </For>
      </div>
      <button type="button" class="ib tool ws-add" title={t('shell.tabbar.openWorkspace')} onClick={() => void pickWorkspaceFolder()}>
        <Icon name="plus" />
      </button>
      <span class="sp" data-tauri-drag-region />
      <Show when={!state.rightPanel.open}>
        <button type="button" class="ib tool" title={t('shell.tabbar.openRight')} onClick={() => setRightPanel({ open: true })}>
          <Icon name="panel-r" />
        </button>
        <WindowControls />
      </Show>
    </div>
  );
}

async function workspaceMenu(path: string, anchor: DOMRect): Promise<void> {
  const paths = state.workspaces.map((w) => w.path);
  const i = paths.indexOf(path);
  // 분할 보기에 든 탭(묶음이든 빈 옆자리든)에만 '분할 보기 닫기'를 둔다. 여는 것은 탭을 화면에 끌어 놓는다.
  const inSplit = !!state.sideBySide?.includes(path) || state.splitPending === path;
  const picked = await openMenu(anchor, [
    { id: 'close', label: t('shell.menu.close'), keybinding: commandKeyLabel('shell.closeWorkspace') },
    { id: 'others', label: t('shell.menu.closeOthers'), disabled: paths.length < 2 },
    { id: 'right', label: t('shell.menu.closeRight'), disabled: i === paths.length - 1 },
    { separator: true },
    ...(inSplit ? [{ id: 'unsplit', label: t('shell.menu.closeSplit') }, { separator: true as const }] : []),
    ...(deviceOf(path) === LOCAL ? [{ id: 'reveal', label: t('shell.menu.reveal') }] : []),
    { id: 'copy', label: t('shell.menu.copyPath') },
  ], { probe: 'overlay.rc-wtab' });
  switch (picked) {
    case 'close':
      return void requestCloseWorkspaces([path]);
    case 'others':
      return void requestCloseWorkspaces(paths.filter((p) => p !== path));
    case 'right':
      return void requestCloseWorkspaces(paths.slice(i + 1));
    case 'unsplit':
      return closeSplit();
    case 'reveal':
      return void revealInFinder(path);
    case 'copy':
      return void copyText(displayPath(path));
  }
}

// ─── 탭 끌기(Chrome처럼 잡고 밀어 순서 바꾸기) ───

/** 방금 끌기를 했다: 끌기를 마친 뒤 따라오는 click은 탭 고르기로 치지 않는다. */
let dragged = false;

type StageDrop = { target: string; side: 'left' | 'right'; rect: DOMRect };

/** 탭을 화면(무대)으로 끌었을 때 놓일 카드와 쪽. 포인터가 가로로 걸친 카드(가름선 틈이면 가까운 카드)의 절반으로 정한다. 놓을 수 없는 자리면 null. */
function stageSide(path: string, strip: HTMLElement, ev: PointerEvent): StageDrop | null {
  const stage = [...document.querySelectorAll<HTMLElement>('[data-probe="shell.stage"]')].find((e) => e.getBoundingClientRect().width > 0);
  if (!stage || ev.clientY < strip.getBoundingClientRect().bottom + 8) return null;
  const r = stage.getBoundingClientRect();
  if (ev.clientX < r.left || ev.clientX > r.right || ev.clientY > r.bottom) return null;
  const cards = [...stage.querySelectorAll<HTMLElement>('[data-probe="shell.card"]:not([hidden])')];
  const dist = (c: DOMRect) => (ev.clientX < c.left ? c.left - ev.clientX : ev.clientX > c.right ? ev.clientX - c.right : 0);
  const card = cards.map((el) => ({ el, rect: el.getBoundingClientRect() })).sort((a, b) => dist(a.rect) - dist(b.rect))[0];
  if (!card) return null;
  const target = card.el.dataset.workspace!;
  const c = card.rect;
  const side = ev.clientX < c.left + c.width / 2 ? 'left' : 'right';
  const before = unwrap(state);
  if (dropWorkspaceAction(before, path, target, side) === before) return null;
  // 옆자리가 빈 분할이면 빈자리 전체, 아니면 그 카드의 놓을 쪽 절반을 칠한다.
  const empty = document.querySelector<HTMLElement>('[data-probe="shell.card.empty"]');
  if (empty) return { target, side, rect: empty.getBoundingClientRect() };
  const half = c.width / 2;
  return { target, side, rect: new DOMRect(side === 'left' ? c.left : c.left + half, c.top, half, c.height) };
}

function startTabDrag(e: PointerEvent, path: string): void {
  if (e.button !== 0 || (e.target as Element).closest('.x')) return;
  const el = e.currentTarget as HTMLElement;
  const strip = el.closest('.wtabs') as HTMLElement | null;
  if (!strip) return;
  // 옮기는 것은 탭 묶음이다: 홀로 선 탭이면 그 탭, 나란히 띄운 묶음이면 묶음 전체.
  const unit = [...strip.children].find((c) => c.contains(el)) as HTMLElement | undefined;
  if (!unit) return;
  const x0 = e.clientX;
  const y0 = e.clientY;
  const startLeft = unit.offsetLeft;
  let moving = false;
  let drop: StageDrop | null = null;
  let zone: HTMLElement | null = null;
  dragged = false;
  // 위치는 offsetLeft로 잰다(transform·움직이는 중인 애니메이션에 흔들리지 않는다).
  // 끄는 탭은 줄 맨 앞보다 왼쪽으로는 가지 않는다. 맨 끝보다 오른쪽으로 끌면 탭 줄이 그만큼 늘어 '+'가 함께 밀린다(Chrome).
  const left = (ev: PointerEvent) => {
    const first = Math.min(...[...strip.children].map((c) => (c as HTMLElement).offsetLeft));
    return Math.max(first, startLeft + ev.clientX - x0);
  };
  const place = (ev: PointerEvent) => {
    const at = left(ev);
    unit.style.transform = `translateX(${at - unit.offsetLeft}px)`;
    const end = Math.max(...[...strip.children].map((c) => (c as HTMLElement).offsetLeft + (c as HTMLElement).offsetWidth));
    strip.style.setProperty('--drag-extra', `${Math.max(0, at + unit.offsetWidth - end)}px`);
  };
  // 화면에 놓을 자리 표시(세션 탭 끌기의 놓일 자리와 같은 모양).
  const showZone = (d: typeof drop) => {
    drop = d;
    unit.classList.toggle('off-strip', !!d);
    if (!d) {
      zone?.remove();
      zone = null;
      return;
    }
    if (!zone) {
      zone = document.createElement('div');
      zone.className = 'ws-drop-zone';
      document.body.append(zone);
    }
    Object.assign(zone.style, { left: `${d.rect.left}px`, top: `${d.rect.top}px`, width: `${d.rect.width}px`, height: `${d.rect.height}px` });
  };
  const move = (ev: PointerEvent) => {
    // 단추를 뗀 신호를 놓쳤으면(창 밖에서 뗌 등) 여기서 끝낸다.
    if (ev.buttons === 0) return end();
    if (!moving) {
      if (Math.hypot(ev.clientX - x0, ev.clientY - y0) < 5) return;
      moving = true;
      dragged = true;
      strip.classList.add('dragging');
      unit.classList.add('lifted');
    }
    // 화면 위에서는 순서를 바꾸지 않고 놓일 쪽만 보인다. 묶음(나란히 띄운 탭들)을 끌 때는 나누지 않는다.
    const d = unit.classList.contains('pair') ? null : stageSide(path, strip, ev);
    showZone(d);
    if (!d) {
      // Chrome처럼 끄는 탭의 앞 모서리가 옆 탭의 가운데를 넘으면 자리를 바꾼다(맨 앞 탭과도 바꿀 수 있고, 폭이 달라도 흔들리지 않는다).
      const l = left(ev);
      const r = l + unit.offsetWidth;
      const kids = [...strip.children];
      const from = kids.indexOf(unit);
      const others = kids.filter((c): c is HTMLElement => c instanceof HTMLElement && c !== unit);
      const to = others.filter((o) => {
        const c = o.offsetLeft + o.offsetWidth / 2;
        return kids.indexOf(o) < from ? l >= c : r > c;
      }).length;
      if (to !== from) {
        // FLIP: 옮기기 전 자리를 적어 두고, 옮긴 뒤 비켜난 탭을 옛 자리에서 새 자리로 미끄러뜨린다.
        const before = new Map(others.map((o) => [o, o.offsetLeft]));
        moveWorkspace(path, to);
        for (const o of others) {
          const dx = before.get(o)! - o.offsetLeft;
          if (dx) o.animate([{ transform: `translateX(${dx}px)` }, { transform: 'none' }], { duration: 160, easing: 'ease-out' });
        }
      }
    }
    place(ev);
  };
  // 끌기 신호는 창 전체에서 받는다. 순서가 바뀌면 탭 요소가 다른 자리로 옮겨지며 포인터 붙잡기가 풀려, 탭에만 걸어 두면
  // 화면 쪽에서 뗀 신호를 놓쳐 끌기가 끝나지 않는다.
  const end = () => {
    window.removeEventListener('pointermove', move, true);
    window.removeEventListener('pointerup', end, true);
    window.removeEventListener('pointercancel', end, true);
    window.removeEventListener('blur', end);
    strip.classList.remove('dragging');
    strip.style.removeProperty('--drag-extra');
    const target = drop;
    showZone(null);
    if (moving) {
      // 놓으면 포인터 자리에서 제자리로 내려앉는다.
      const from = unit.style.transform;
      unit.style.transform = '';
      unit.classList.remove('lifted');
      if (from) unit.animate([{ transform: from }, { transform: 'none' }], { duration: 140, easing: 'ease-out' });
    }
    if (target) dropWorkspace(path, target.target, target.side);
    // click이 pointerup 뒤에 오므로 그 다음 차례에 푼다.
    setTimeout(() => (dragged = false), 0);
  };
  window.addEventListener('pointermove', move, true);
  window.addEventListener('pointerup', end, true);
  window.addEventListener('pointercancel', end, true);
  window.addEventListener('blur', end);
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
      title={displayPath(props.path)}
      data-probe="shell.tabbar.tab"
      data-path={props.path}
      onClick={() => {
        if (dragged) return;
        focusWorkspace(props.path);
      }}
      onPointerDown={(e) => startTabDrag(e, props.path)}
      onKeyDown={onKey}
      onContextMenu={(e) => {
        e.preventDefault();
        void workspaceMenu(props.path, new DOMRect(e.clientX, e.clientY, 0, 0));
      }}
    >
      <span class="nm" title={w()?.title}>
        {workspaceName(w()?.title ?? '', props.path)}
      </span>
      <span class="sp" />
      <HostMark at={props.path} />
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
