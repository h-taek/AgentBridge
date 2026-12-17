// 가운데 탭 영역(spec/02 6.1절, 목업 01 .stage). 분할은 두 층이다.
// - 워크스페이스 사이: 나란히 띄운 둘만 떨어진 카드(테두리·틈·꼬리)로, 하나면 내용이 판 전체를 채운다.
// - 워크스페이스 안: VS Code 편집기 그룹처럼 칸마다 납작한 탭 줄.
//
// 탭 몸체는 카드·그룹 안에 그리지 않는다. 탭 영역 위 한 층(.bodies)에 탭 id 키로 한 번만 그리고, 자기 그룹의 자리(.views)
// 사각형을 따라 위치만 옮긴다. 그래서 다른 워크스페이스를 닫거나, 그룹을 나누거나, 탭을 다른 그룹으로 옮겨도 몸체가 다시
// 마운트되지 않는다(세션 탭 몸체는 onCleanup에서 detach한다, spec/02 2.1절). DOM을 옮기지 않으니 iframe도 다시 불러오지 않는다.
// 모든 탭 몸체는 늘 마운트해 두고 가린다.
import { For, Index, Show, createEffect, createMemo, createSignal, onCleanup, onMount } from 'solid-js';
import { Dynamic } from 'solid-js/web';
import { t } from '../i18n';
import { openMenu } from '../overlays';
import { findTab, findWorkspace, sessionIdOf, visibleWorkspaces } from '../state/actions';
import type { Layout, Tab } from '../state/model';
import { dropTab, focusGroup, focusTab, moveTab, resizeLayout, setSideBySide, splitGroup, state } from '../state/store';
import { getTabKind } from '../tabs/registry';
import { StatusDot } from '../ui/dot';
import { Icon } from '../ui/icons';
import { requestCloseTabs } from './actions';
import { dragWithPointer } from './drag';

const DRAG_TYPE = 'application/x-agentbridge-tab';

/** 탭을 끄는 동안에는 몸체 층이 포인터를 받지 않아 아래 그룹 자리가 놓기를 받는다. */
const [dragging, setDragging] = createSignal(false);
/** 끄는 탭을 놓을 그룹과 자리. 표시는 몸체 위에 보이도록 몸체 층에 그린다. */
const [dropHint, setDropHint] = createSignal<{ gid: string; zone: 'center' | 'right' | 'down' } | null>(null);

// ─── 그룹 자리 ───

interface Rect {
  left: number;
  top: number;
  width: number;
  height: number;
  radius: string;
}

const slots = new Map<string, HTMLElement>();
const [rects, setRects] = createSignal<ReadonlyMap<string, Rect>>(new Map());
let layer: HTMLElement | undefined;
let measuring = false;
// ResizeObserver 콜백은 배치 뒤·그리기 전에 불리므로 그 자리에서 재면 바뀐 좌표가 같은 프레임에 그려진다.
const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(() => measure());

function scheduleMeasure(): void {
  if (measuring) return;
  measuring = true;
  const run = () => {
    measuring = false;
    measure();
  };
  if (typeof requestAnimationFrame === 'function') requestAnimationFrame(run);
  else setTimeout(run, 0);
}

/** 자리마다 몸체 층 기준 사각형. 나란히 띄운 카드의 아래 모서리에 닿으면 그 모서리를 카드처럼 둥글린다. */
function measure(): void {
  if (!layer) return;
  const base = layer.getBoundingClientRect();
  const next = new Map<string, Rect>();
  for (const [gid, el] of slots) {
    if (!el.isConnected) continue;
    const r = el.getBoundingClientRect();
    if (r.width === 0 && r.height === 0) continue;
    const card = el.closest('.card.framed')?.getBoundingClientRect();
    const near = (a: number, b: number) => Math.abs(a - b) < 1.5;
    const bottom = card && near(r.bottom, card.bottom);
    const bl = bottom && near(r.left, card.left) ? '9px' : '0';
    const br = bottom && near(r.right, card.right) ? '9px' : '0';
    next.set(gid, { left: r.left - base.left, top: r.top - base.top, width: r.width, height: r.height, radius: `0 0 ${br} ${bl}` });
  }
  setRects(next);
}

function registerSlot(gid: string, el: HTMLElement): void {
  slots.set(gid, el);
  observer?.observe(el);
  scheduleMeasure();
  onCleanup(() => {
    if (slots.get(gid) === el) slots.delete(gid);
    observer?.unobserve(el);
    scheduleMeasure();
  });
}

// ─── 탭 영역 ───

export function Stage() {
  const visible = createMemo(() => (state.center === 'tabs' ? visibleWorkspaces(state) : []));
  const two = () => visible().length === 2;
  // 워크스페이스는 경로로 묶는다(배열 위치로 맞추면 앞을 닫을 때 뒤 카드가 앞 카드 자리로 다시 그려진다).
  const paths = createMemo(() => state.workspaces.map((w) => w.path), undefined, {
    equals: (a, b) => a.length === b.length && a.every((p, i) => p === b[i]),
  });
  // 배치·패널·창 크기가 바뀌면 자리를 다시 잰다(크기가 그대로인 이동은 ResizeObserver가 모른다).
  createEffect(() => {
    void JSON.stringify(state.workspaces.map((w) => w.layout));
    void visible();
    void state.left.open;
    void state.rightPanel.open;
    void state.rightPanel.width;
    scheduleMeasure();
  });
  return (
    <>
      <div class="stage" classList={{ two: two() }} data-probe="shell.stage">
        <For each={paths()}>{(path) => <Card path={path} shown={visible().includes(path)} framed={two()} />}</For>
      </div>
      <Bodies visible={visible()} />
    </>
  );
}

function Bodies(props: { visible: string[] }) {
  let el!: HTMLDivElement;
  onMount(() => {
    layer = el;
    observer?.observe(el);
    window.addEventListener('resize', scheduleMeasure);
    scheduleMeasure();
  });
  onCleanup(() => {
    if (layer === el) layer = undefined;
    observer?.unobserve(el);
    window.removeEventListener('resize', scheduleMeasure);
  });
  // 몸체는 생긴 순서로 둔다. 탭·워크스페이스 순서가 바뀌어도 DOM 노드를 다시 끼우지 않는다(iframe이 다시 불러오지 않게).
  // 닫힌 탭만 빼고, 새 탭은 뒤에 붙인다.
  const ids = createMemo<string[]>(
    (prev) => {
      const now = state.workspaces.flatMap((w) => Object.values(w.groups).flatMap((g) => g.tabs.map((x) => x.id)));
      const live = new Set(now);
      const kept = prev.filter((id) => live.has(id));
      const seen = new Set(kept);
      for (const id of now) if (!seen.has(id)) kept.push(id);
      return kept;
    },
    [],
    { equals: (a, b) => a.length === b.length && a.every((x, i) => x === b[i]) },
  );
  const hint = () => {
    const h = dropHint();
    const r = h ? rects().get(h.gid) : undefined;
    if (!h || !r) return undefined;
    const w = h.zone === 'right' ? r.width / 2 : r.width;
    const top = h.zone === 'down' ? r.top + r.height / 2 : r.top;
    const height = h.zone === 'down' ? r.height / 2 : r.height;
    return { left: `${r.left + r.width - w}px`, top: `${top}px`, width: `${w}px`, height: `${height}px` };
  };
  return (
    <div ref={el} class="bodies" classList={{ dragging: dragging() }}>
      <For each={ids()}>{(id) => <BodyFrame id={id} visible={props.visible} />}</For>
      <Show when={hint()}>{(style) => <div class="drop-zone" style={style()} />}</Show>
    </div>
  );
}

function BodyFrame(props: { id: string; visible: string[] }) {
  const place = createMemo(() => findTab(state, props.id));
  const workspace = () => findWorkspace(state, place()?.path ?? null);
  const active = () => {
    const p = place();
    return !!p && workspace()?.groups[p.groupId]?.activeTabId === p.tab.id;
  };
  const shown = () => active() && props.visible.includes(place()!.path);
  const focused = () => shown() && state.focusPath === place()!.path && workspace()!.focusGroupId === place()!.groupId;
  const rect = () => (place() ? rects().get(place()!.groupId) : undefined);
  const kind = () => (place() ? getTabKind(place()!.tab.kind) : undefined);
  return (
    <div
      class="body"
      data-tab={props.id}
      hidden={!shown() || !rect()}
      style={
        rect()
          ? {
              left: `${rect()!.left}px`,
              top: `${rect()!.top}px`,
              width: `${rect()!.width}px`,
              height: `${rect()!.height}px`,
              'border-radius': rect()!.radius,
            }
          : undefined
      }
      onPointerDown={() => focusTab(props.id)}
    >
      <Show when={place()}>
        {(p) => (
          <Show when={kind()} fallback={<div class="vbody">{p().tab.title}</div>}>
            {(k) => <Dynamic component={k().Body} tab={p().tab as never} visible={shown()} focused={focused()} />}
          </Show>
        )}
      </Show>
    </div>
  );
}

function Card(props: { path: string; shown: boolean; framed: boolean }) {
  const w = () => findWorkspace(state, props.path);
  const focus = () => state.focusPath === props.path;
  return (
    <Show when={w()}>
      <section
        class="card"
        classList={{ framed: props.framed, focus: props.framed && focus() }}
        hidden={!props.shown}
        data-probe="shell.card"
        data-workspace={props.path}
      >
        <Show when={props.framed}>
          <button type="button" class="ctag" title={t('shell.tabbar.removeFromSplit')} onClick={() => setSideBySide(props.path, null)}>
            <Icon name="x" size={13} />
          </button>
        </Show>
        <div class="groups">
          <LayoutView path={props.path} node={w()!.layout} at={[]} />
        </div>
      </section>
    </Show>
  );
}

function LayoutView(props: { path: string; node: Layout; at: number[] }) {
  const leaf = () => ('group' in props.node ? props.node.group : null);
  return (
    <Show
      when={leaf()}
      keyed
      fallback={<SplitView path={props.path} node={props.node as Extract<Layout, { dir: string }>} at={props.at} />}
    >
      {(gid) => <GroupView path={props.path} gid={gid} />}
    </Show>
  );
}

function SplitView(props: { path: string; node: Extract<Layout, { dir: string }>; at: number[] }) {
  let box!: HTMLDivElement;
  const startDrag = (i: number, e: PointerEvent) => {
    const row = props.node.dir === 'row';
    const total = row ? box.clientWidth : box.clientHeight;
    const start = row ? e.clientX : e.clientY;
    const sizes = [...props.node.sizes];
    const sum = sizes[i - 1] + sizes[i];
    const { path, at } = props;
    dragWithPointer(e, (ev) => {
      const delta = ((row ? ev.clientX : ev.clientY) - start) / total;
      const a = Math.min(sum - 0.08, Math.max(0.08, sizes[i - 1] + delta));
      const next = [...sizes];
      next[i - 1] = a;
      next[i] = sum - a;
      resizeLayout(path, at, next);
    });
  };
  return (
    <div ref={box} class="split" classList={{ column: props.node.dir === 'column' }}>
      <Index each={props.node.children}>
        {(child, i) => (
          <>
            <Show when={i > 0}>
              <div class="gl" onPointerDown={(e) => startDrag(i, e)} />
            </Show>
            <div class="cell" style={{ 'flex-grow': props.node.sizes[i] }}>
              <LayoutView path={props.path} node={child()} at={[...props.at, i]} />
            </div>
          </>
        )}
      </Index>
    </div>
  );
}

function hasTab(e: DragEvent): boolean {
  return !!e.dataTransfer?.types.includes(DRAG_TYPE);
}

function GroupView(props: { path: string; gid: string }) {
  const w = () => findWorkspace(state, props.path);
  const g = () => w()?.groups[props.gid];
  const isFocus = () => state.focusPath === props.path && w()?.focusGroupId === props.gid;
  const setZone = (zone: 'center' | 'right' | 'down' | null) => {
    if (zone) setDropHint({ gid: props.gid, zone });
    else if (dropHint()?.gid === props.gid) setDropHint(null);
  };
  const [before, setBefore] = createSignal<number | null>(null);
  let strip!: HTMLDivElement;
  let views!: HTMLDivElement;
  onMount(() => registerSlot(props.gid, views));

  // 고른 탭이 탭 줄 밖이면 보이게 옮긴다(탭이 많거나 칸이 좁을 때).
  createEffect(() => {
    const id = g()?.activeTabId;
    if (!id) return;
    queueMicrotask(() => strip.querySelector<HTMLElement>(`[data-tab="${CSS.escape(id)}"]`)?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' }));
  });

  const stripIndex = (e: DragEvent): number => {
    const heads = [...strip.querySelectorAll<HTMLElement>('.tab')];
    const i = heads.findIndex((h) => {
      const r = h.getBoundingClientRect();
      return e.clientX < r.left + r.width / 2;
    });
    return i < 0 ? heads.length : i;
  };
  const zoneOf = (e: DragEvent, el: HTMLElement): 'center' | 'right' | 'down' => {
    const r = el.getBoundingClientRect();
    if (e.clientX > r.left + r.width * 0.7) return 'right';
    if (e.clientY > r.top + r.height * 0.7) return 'down';
    return 'center';
  };

  return (
    <div
      class="group"
      classList={{ focus: isFocus() }}
      data-group={props.gid}
      onPointerDown={() => {
        const active = g()?.activeTabId;
        if (active) focusTab(active);
        else focusGroup(props.path, props.gid);
      }}
    >
      <div
        ref={strip}
        class="tabs"
        role="tablist"
        data-probe="card.tabs"
        onWheel={(e) => {
          // 세로 바퀴를 가로 스크롤로 바꾼다(VS Code 탭 줄과 같다).
          if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) strip.scrollLeft += e.deltaY;
        }}
        onDragOver={(e) => {
          if (!hasTab(e)) return;
          e.preventDefault();
          setBefore(stripIndex(e));
        }}
        onDragLeave={() => setBefore(null)}
        onDrop={(e) => {
          const id = e.dataTransfer?.getData(DRAG_TYPE);
          setBefore(null);
          if (!id) return;
          e.preventDefault();
          moveTab(id, props.gid, stripIndex(e));
        }}
      >
        <For each={g()?.tabs.map((x) => x.id) ?? []}>
          {(id, i) => (
            <TabHead path={props.path} gid={props.gid} id={id} dropBefore={before() === i()} />
          )}
        </For>
      </div>
      <div
        ref={views}
        class="views"
        onDragOver={(e) => {
          if (!hasTab(e)) return;
          e.preventDefault();
          setZone(zoneOf(e, e.currentTarget));
        }}
        onDragLeave={() => setZone(null)}
        onDrop={(e) => {
          const id = e.dataTransfer?.getData(DRAG_TYPE);
          const z = zoneOf(e, e.currentTarget);
          setZone(null);
          if (!id) return;
          e.preventDefault();
          dropTab(id, props.gid, z);
        }}
      />
    </div>
  );
}

function TabIcon(props: { tab: Tab }) {
  const session = () => {
    const id = sessionIdOf(props.tab);
    if (id === null) return undefined;
    return Object.values(state.sessions)
      .flat()
      .find((s) => s.sessionId === id);
  };
  return (
    <Show when={session()?.model} fallback={<Icon name={getTabKind(props.tab.kind)?.icon ?? 'file'} size={14} />}>
      <StatusDot harness={session()!.model!} activity={session()!.activity} closed={session()!.closedAt !== null} size={14} />
    </Show>
  );
}

/** 탭 우클릭 메뉴. anchor는 클릭 자리(또는 키보드면 탭 사각형). */
async function tabMenu(path: string, gid: string, tabId: string, anchor: DOMRect): Promise<void> {
  const tabs = findWorkspace(state, path)?.groups[gid]?.tabs ?? [];
  const i = tabs.findIndex((x) => x.id === tabId);
  const picked = await openMenu(anchor, [
    { id: 'close', label: t('shell.menu.close'), keybinding: '⌘W' },
    { id: 'others', label: t('shell.menu.closeOthers'), disabled: tabs.length < 2 },
    { id: 'right', label: t('shell.menu.closeRight'), disabled: i === tabs.length - 1 },
    { separator: true },
    { id: 'split-right', label: t('shell.menu.splitRight') },
    { id: 'split-down', label: t('shell.menu.splitDown') },
  ], { probe: 'overlay.rc-tab' });
  const ids = tabs.map((x) => x.id);
  switch (picked) {
    case 'close':
      return void requestCloseTabs([tabId]);
    case 'others':
      return void requestCloseTabs(ids.filter((id) => id !== tabId));
    case 'right':
      return void requestCloseTabs(ids.slice(i + 1));
    case 'split-right':
      return splitGroup(gid, 'row', tabId);
    case 'split-down':
      return splitGroup(gid, 'column', tabId);
  }
}

function TabHead(props: { path: string; gid: string; id: string; dropBefore: boolean }) {
  const tab = () => findWorkspace(state, props.path)?.groups[props.gid]?.tabs.find((x) => x.id === props.id);
  const active = () => findWorkspace(state, props.path)?.groups[props.gid]?.activeTabId === props.id;
  const title = () => {
    const x = tab();
    return x ? (getTabKind(x.kind)?.title(x as never) ?? x.title) : '';
  };
  const onKey = (e: KeyboardEvent) => {
    const el = e.currentTarget as HTMLElement;
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      focusTab(props.id);
    } else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
      e.preventDefault();
      const next = (e.key === 'ArrowRight' ? el.nextElementSibling : el.previousElementSibling) as HTMLElement | null;
      if (next?.dataset.tab) {
        focusTab(next.dataset.tab);
        next.focus();
      }
    } else if (e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)) {
      e.preventDefault();
      void tabMenu(props.path, props.gid, props.id, el.getBoundingClientRect());
    }
  };
  return (
    <Show when={tab()}>
      {(x) => (
        <div
          class="tab"
          classList={{ on: active(), 'drop-before': props.dropBefore }}
          role="tab"
          tabindex={active() ? 0 : -1}
          aria-selected={active()}
          draggable={true}
          data-probe="card.tab"
          data-tab={props.id}
          onClick={() => focusTab(props.id)}
          onKeyDown={onKey}
          onContextMenu={(e) => {
            e.preventDefault();
            void tabMenu(props.path, props.gid, props.id, new DOMRect(e.clientX, e.clientY, 0, 0));
          }}
          onDragStart={(e) => {
            e.dataTransfer?.setData(DRAG_TYPE, props.id);
            if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
            setDragging(true);
          }}
          onDragEnd={() => {
            setDragging(false);
            setDropHint(null);
          }}
        >
          <TabIcon tab={x()} />
          {title()}
        </div>
      )}
    </Show>
  );
}
