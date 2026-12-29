// 가운데 탭 영역(spec/02 6.1절, 목업 01 .stage). 분할은 두 층이다.
// - 워크스페이스 사이: 나란히 띄운 둘만 떨어진 카드(테두리·틈·꼬리)로, 하나면 내용이 판 전체를 채운다.
// - 워크스페이스 안: VS Code 편집기 그룹처럼 칸마다 납작한 탭 줄.
//
// 탭 몸체는 카드·그룹 안에 그리지 않는다. 탭 영역 위 한 층(.bodies)에 탭 id 키로 한 번만 그리고, 자기 그룹의 자리(.views)
// 사각형을 따라 위치만 옮긴다. 그래서 다른 워크스페이스를 닫거나, 그룹을 나누거나, 탭을 다른 그룹으로 옮겨도 몸체가 다시
// 마운트되지 않는다(세션 탭 몸체는 onCleanup에서 detach한다, spec/02 2.1절). DOM을 옮기지 않으니 iframe도 다시 불러오지 않는다.
// 모든 탭 몸체는 늘 마운트해 두고 가린다.
import { For, Index, Show, createEffect, createMemo, createSignal, onCleanup, onMount } from 'solid-js';
import { connectHost, hostState, online } from '../core/devices';
import { deviceOf, pathOf, type Device } from '../core/ref';
import { Dynamic } from 'solid-js/web';
import { t } from '../i18n';
import { openMenu } from '../overlays';
import { equalSizes, findTab, findWorkspace, isPinnedTab, sessionIdOf, visibleWorkspaces, pendingSplitShown, type Zone } from '../state/actions';
import type { Harness } from '@ergane/ui/protocol';
import type { Layout, Tab } from '../state/model';
import { dropTab, focusGroup, focusTab, moveTab, startSession, resizeLayout, removeFromSplit, setGroupLocked, setSplitSize, splitGroup, state, closeSplit, focusWorkspace } from '../state/store';
import { getTabKind } from '../tabs/registry';
import { harnessColor, StatusDot } from '../ui/dot';
import { Icon } from '../ui/icons';
import { runCommand } from '../commands/registry';
import { catalog, isMissing, refreshInstall } from '../screens/new-session/catalog';
import { HARNESSES, harnessName } from '../screens/new-session/model';
import { pickWorkspaceFolder, requestCloseTabs } from './actions';
import { dragWithPointer } from './drag';
import { ownerOf } from '../tabs/browser/agent/owners';


/** 탭을 끄는 동안에는 몸체 층이 포인터를 받지 않는다(몸체 속 iframe·터미널이 움직임을 삼키지 않게). */
const [dragging, setDragging] = createSignal(false);
/** 끄는 탭(이나 파일)을 놓을 그룹과 자리. 표시는 몸체 위에 보이도록 몸체 층에 그린다. `prompt`면 면 가운데에 Shift 안내를 띄운다. */
const [dropHint, setDropHint] = createSignal<{ gid: string; zone: Zone; prompt?: boolean } | null>(null);
/** 끄는 탭을 탭 줄 사이에 넣을 자리(그 그룹 탭 줄의 몇 번째 앞). */
const [stripHint, setStripHint] = createSignal<{ gid: string; index: number } | null>(null);

// ─── 탭 끌기 ───
// 웹뷰의 HTML 끌어 놓기는 쓰지 않는다: 창이 Finder 파일 끌어 놓기를 받으려고 끌기를 네이티브에서 가로채 페이지에 dragover·drop이
// 오지 않는다. 포인터로 직접 끈다(VS Code처럼 탭 모양이 포인터를 따라가고, 놓일 자리를 칠한다).

function stripIndexAt(strip: HTMLElement, x: number): number {
  const heads = [...strip.querySelectorAll<HTMLElement>('.tab')];
  const i = heads.findIndex((h) => {
    const r = h.getBoundingClientRect();
    return x < r.left + r.width / 2;
  });
  return i < 0 ? heads.length : i;
}

function zoneAt(el: HTMLElement, x: number, y: number): Zone {
  const r = el.getBoundingClientRect();
  const across = (x - r.left) / r.width;
  const down = (y - r.top) / r.height;
  if (across < 0.3) return 'left';
  if (across > 0.7) return 'right';
  if (down < 0.3) return 'up';
  if (down > 0.7) return 'down';
  return 'center';
}

const inside = (el: Element | null, x: number, y: number): el is HTMLElement => {
  if (!el) return false;
  const r = el.getBoundingClientRect();
  return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
};

type DropTarget = { gid: string; index: number } | { gid: string; zone: Zone };

/**
 * 파일 끌어 놓기(spec/02 6.3절)가 놓일 칸과 자리. 탭 끌기와 같은 판정이고, 탭 줄에 놓으면 그 칸 가운데로 본다. 화면에 보이는 모든
 * 워크스페이스의 칸을 본다(나란히 띄운 카드 포함).
 */
export function fileDropTarget(x: number, y: number): { gid: string; zone: Zone } | null {
  const known = new Set(state.workspaces.flatMap((w) => Object.keys(w.groups)));
  for (const g of document.querySelectorAll<HTMLElement>('.group[data-group]')) {
    const gid = g.dataset.group!;
    if (!known.has(gid)) continue;
    if (inside(g.querySelector('.tabbar'), x, y)) return { gid, zone: 'center' };
    const views = g.querySelector('.views');
    if (inside(views, x, y)) return { gid, zone: zoneAt(views, x, y) };
  }
  return null;
}

/** 파일 끌기의 놓을 자리 표시(탭 끌기와 같은 면). null이면 걷는다. */
export function showFileDrop(hint: { gid: string; zone: Zone; prompt: boolean } | null): void {
  setDropHint(hint);
}

/** 포인터 아래 놓을 곳. 같은 워크스페이스의 그룹만 받는다(dropTab과 같다). */
function targetAt(path: string, x: number, y: number, pinned: boolean): DropTarget | null {
  const groups = findWorkspace(state, path)?.groups ?? {};
  for (const g of document.querySelectorAll<HTMLElement>('.group[data-group]')) {
    const gid = g.dataset.group!;
    if (!(gid in groups)) continue;
    // 탭 줄 전체(탭 · '+' · 빈 곳)에 놓으면 그 줄에 들어간다. 자리는 탭 머리로 센다.
    const strip = g.querySelector('.tabbar');
    // 고정되지 않은 탭은 고정된 탭 앞에 놓이지 않는다.
    const first = pinned ? 0 : groups[gid].tabs.filter((tab) => isPinnedTab(state, tab)).length;
    if (inside(strip, x, y)) return { gid, index: Math.max(first, stripIndexAt(strip, x)) };
    const views = g.querySelector('.views');
    if (inside(views, x, y)) return { gid, zone: zoneAt(views, x, y) };
  }
  return null;
}

function startTabDrag(e: PointerEvent, path: string, id: string): void {
  if (e.button !== 0) return;
  const src = e.currentTarget as HTMLElement;
  const x0 = e.clientX;
  const y0 = e.clientY;
  let ghost: HTMLElement | null = null;
  let target: DropTarget | null = null;
  const show = (t: DropTarget | null) => {
    target = t;
    setStripHint(t && 'index' in t ? t : null);
    setDropHint(t && 'zone' in t ? t : null);
  };
  const move = (ev: PointerEvent) => {
    if (!ghost) {
      if (Math.hypot(ev.clientX - x0, ev.clientY - y0) < 5) return;
      ghost = src.cloneNode(true) as HTMLElement;
      ghost.className = 'tab tab-ghost';
      document.body.append(ghost);
      src.classList.add('dragging');
      setDragging(true);
      try {
        src.setPointerCapture(ev.pointerId);
      } catch {
        // 창 안 움직임은 window에서 받는다.
      }
    }
    ghost.style.transform = `translate(${ev.clientX + 10}px, ${ev.clientY + 8}px)`;
    const tab = findTab(state, id)?.tab;
    show(targetAt(path, ev.clientX, ev.clientY, !!tab && isPinnedTab(state, tab)));
  };
  const finish = (drop: boolean) => {
    window.removeEventListener('pointermove', move, true);
    window.removeEventListener('pointerup', up, true);
    window.removeEventListener('pointercancel', cancel, true);
    window.removeEventListener('keydown', key, true);
    window.removeEventListener('blur', cancel);
    if (!ghost) return;
    ghost.remove();
    src.classList.remove('dragging');
    setDragging(false);
    const t = target;
    show(null);
    if (!drop || !t) return;
    if ('index' in t) moveTab(id, t.gid, t.index);
    else dropTab(id, t.gid, t.zone);
  };
  const up = () => finish(true);
  const cancel = () => finish(false);
  const key = (ev: KeyboardEvent) => {
    if (ev.key !== 'Escape' || !ghost) return;
    ev.preventDefault();
    ev.stopPropagation();
    cancel();
  };
  window.addEventListener('pointermove', move, true);
  window.addEventListener('pointerup', up, true);
  window.addEventListener('pointercancel', cancel, true);
  window.addEventListener('keydown', key, true);
  window.addEventListener('blur', cancel);
}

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
  const pending = () => pendingSplitShown(state);
  let stage!: HTMLDivElement;
  // 카드 수(옆자리가 빈 분할은 둘)와 몫. 저장된 몫이 다른 카드 수의 것이면 같은 몫으로 그린다.
  const count = () => (pending() ? 2 : visible().length);
  const multi = () => count() >= 2;
  const sizes = () => (state.splitSizes.length === count() ? state.splitSizes : equalSizes(count()));
  // i번째 가름선 끌기: 포인터가 있는 자리(가름선 폭 8px의 가운데)를 i번째와 i+1번째 카드의 경계로 삼는다.
  const startSplitDrag = (i: number, e: PointerEvent) => {
    const box = stage.getBoundingClientRect();
    const cs = getComputedStyle(stage);
    const left = box.left + parseFloat(cs.paddingLeft);
    const n = count();
    const width = box.width - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight) - 8 * (n - 1);
    dragWithPointer(e, (ev) => setSplitSize(n, i, (ev.clientX - left - 8 * i - 4) / width));
  };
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
    void state.splitSizes;
    scheduleMeasure();
  });
  return (
    <>
      <div
        ref={stage}
        class="stage"
        classList={{ multi: multi() }}
        style={multi() ? { 'grid-template-columns': sizes().map((x) => `minmax(0, ${x}fr)`).join(' 8px ') } : {}}
        data-probe="shell.stage"
      >
        <For each={paths()}>
          {(path) => <Card path={path} shown={visible().includes(path)} framed={multi()} order={2 * Math.max(0, visible().indexOf(path)) + 1} />}
        </For>
        <Index each={Array.from({ length: Math.max(0, count() - 1) })}>
          {(_, i) => <div class="wsplit" style={{ order: 2 * i + 2 }} data-probe="shell.stage.divider" onPointerDown={(e) => startSplitDrag(i, e)} />}
        </Index>
        <Show when={pending()}>
          <EmptySplit />
        </Show>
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
    const w = h.zone === 'left' || h.zone === 'right' ? r.width / 2 : r.width;
    const height = h.zone === 'up' || h.zone === 'down' ? r.height / 2 : r.height;
    const left = h.zone === 'right' ? r.left + w : r.left;
    const top = h.zone === 'down' ? r.top + height : r.top;
    return { left: `${left}px`, top: `${top}px`, width: `${w}px`, height: `${height}px` };
  };
  return (
    <div ref={el} class="bodies" classList={{ dragging: dragging() }}>
      <For each={ids()}>{(id) => <BodyFrame id={id} visible={props.visible} />}</For>
      <Show when={hint()}>
        {(style) => (
          <div class="drop-zone" style={style()}>
            <Show when={dropHint()?.prompt}>
              <DropPrompt />
            </Show>
          </div>
        )}
      </Show>
    </div>
  );
}

/** VS Code 'Hold __Shift__ to drop into editor'와 같은 안내. 문구의 `{0}` 자리에 굵은 Shift를 넣는다. */
function DropPrompt() {
  const [before, after] = t('shell.drop.prompt', ['\u0000']).split('\u0000');
  return (
    <span class="drop-prompt" data-probe="drop.prompt">
      {before}
      <b>Shift</b>
      {after}
    </span>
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
  const host = () => deviceOf(place()?.path);
  // 몸체에 넘기는 탭·종류는 마지막 값을 쥔다. 탭이 닫히는 그 갱신에서 몸체 안 계산이 먼저 돌아 사라진 값을 읽으면(Show의
  // keyed 접근자) 오류가 나 갱신 전체가 멈춘다(탭이 닫히지 않는다).
  const lastTab = createMemo<Tab | undefined>((prev) => place()?.tab ?? prev);
  const lastKind = createMemo<ReturnType<typeof getTabKind>>((prev) => kind() ?? prev);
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
      <OfflineBand host={host()} />
      <Show when={place()}>
        <Show when={kind()} fallback={<div class="vbody">{lastTab()?.title}</div>}>
          {/* 끊긴 동안 입력을 막는다. 브라우저 탭은 이 기기에서 도는 페이지라 그대로 둔다. */}
          <div class="bodyin" inert={!online(host()) && lastTab()?.kind !== 'browser'}>
            <Dynamic component={lastKind()!.Body} tab={lastTab() as never} visible={shown()} focused={focused()} />
          </div>
        </Show>
      </Show>
    </div>
  );
}

/** 끊긴 원격 탭 위의 띠. 저절로 다시 붙는 중이 아니면 '다시 연결'을 둔다(spec/02 6.12절). */
function OfflineBand(props: { host: Device }) {
  const s = () => hostState(props.host);
  const text = () => (s()?.state === 'connecting' ? 'connecting' : s()?.retrying ? 'retrying' : 'offline');
  return (
    <Show when={!online(props.host)}>
      <div class="offband" data-probe="shell.offline">
        <span>{t(`remote.band.${text()}`, [props.host])}</span>
        <span class="sp" />
        <Show when={text() === 'offline'}>
          <button type="button" class="btn2" onClick={() => void connectHost(props.host)}>
            {t('remote.reconnect')}
          </button>
        </Show>
      </div>
    </Show>
  );
}

/** 분할 보기의 빈 옆자리(Chrome 분할 보기). 윗단 탭을 누르거나 여기 목록에서 고르면 그 워크스페이스가 들어간다. */
function EmptySplit() {
  const others = () => state.workspaces.filter((w) => w.path !== state.splitPending);
  return (
    <section class="card framed empty-split" style={{ order: 3 }} data-probe="shell.card.empty">
      <button type="button" class="ctag" data-layer-hit title={t('shell.menu.closeSplit')} onClick={() => closeSplit()}>
        <Icon name="x" size={13} />
      </button>
      <div class="es">
        <div class="es-t">{t('shell.split.emptyTitle')}</div>
        <div class="es-h">{t('shell.split.emptyHint')}</div>
        <div class="es-list">
          <For each={others()}>
            {(w) => (
              <button type="button" class="es-row" title={pathOf(w.path)} onClick={() => focusWorkspace(w.path)}>
                <Icon name="folder" size={14} />
                <span>{w.path.split('/').pop()}</span>
              </button>
            )}
          </For>
          <button type="button" class="es-row" onClick={() => void pickWorkspaceFolder()}>
            <Icon name="plus" size={14} />
            <span>{t('shell.split.openFolder')}</span>
          </button>
        </div>
      </div>
    </section>
  );
}

function Card(props: { path: string; shown: boolean; framed: boolean; order: number }) {
  const w = () => findWorkspace(state, props.path);
  const focus = () => state.focusPath === props.path;
  return (
    <Show when={w()}>
      <section
        class="card"
        classList={{ framed: props.framed, focus: props.framed && focus() }}
        hidden={!props.shown}
        style={{ order: props.order }}
        data-probe="shell.card"
        data-workspace={props.path}
      >
        <Show when={props.framed}>
          <button type="button" class="ctag" data-layer-hit title={t('shell.tabbar.removeFromSplit')} onClick={() => removeFromSplit(props.path)}>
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

function GroupView(props: { path: string; gid: string }) {
  const w = () => findWorkspace(state, props.path);
  const g = () => w()?.groups[props.gid];
  const isFocus = () => state.focusPath === props.path && w()?.focusGroupId === props.gid;
  let strip!: HTMLDivElement;
  let views!: HTMLDivElement;
  onMount(() => registerSlot(props.gid, views));

  // 고른 탭이 탭 줄 밖이면 보이게 옮긴다(탭이 많거나 칸이 좁을 때).
  createEffect(() => {
    const id = g()?.activeTabId;
    if (!id) return;
    queueMicrotask(() => strip.querySelector<HTMLElement>(`[data-tab="${CSS.escape(id)}"]`)?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' }));
  });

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
      {/* 탭 줄: 탭은 안쪽 줄(.tabs)만 가로로 스크롤하고, '+'는 그 바로 뒤에, 자물쇠는 오른쪽 끝에 붙는다. 탭이 넘치면 안쪽 줄이
          남은 폭을 다 써 '+'와 자물쇠가 오른쪽에 남는다(탭 위에 겹치지 않는다). */}
      <div class="tabbar">
        <div
          ref={strip}
          class="tabs"
          role="tablist"
          data-probe="card.tabs"
          onWheel={(e) => {
            // 세로 바퀴를 가로 스크롤로 바꾼다(VS Code 탭 줄과 같다).
            if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) strip.scrollLeft += e.deltaY;
          }}
        >
          <For each={g()?.tabs.map((x) => x.id) ?? []}>
            {(id, i) => {
              const at = () => {
                const h = stripHint();
                return h?.gid === props.gid ? h.index : -1;
              };
              return (
                <TabHead
                  path={props.path}
                  gid={props.gid}
                  id={id}
                  dropBefore={at() === i()}
                  dropAfter={at() === (g()?.tabs.length ?? 0) && i() === (g()?.tabs.length ?? 0) - 1}
                />
              );
            }}
          </For>
        </div>
        <span
          class="tab-add"
          role="button"
          title={t('shell.addTab.title')}
          data-probe="card.tabs.add"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={(e) => void addTab(props.path, props.gid, e.currentTarget)}
        >
          <Icon name="plus" size={14} />
        </span>
        <span
          class="tab-lock"
          classList={{ on: !!g()?.locked }}
          role="button"
          aria-pressed={!!g()?.locked}
          title={t(g()?.locked ? 'shell.menu.unlockGroup' : 'shell.menu.lockGroup')}
          data-probe="card.tabs.lock"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => setGroupLocked(props.gid, !g()?.locked)}
        >
          <Icon name={g()?.locked ? 'lock' : 'lock-open'} size={13} />
        </span>
      </div>
      <div ref={views} class="views" />
    </div>
  );
}

function TabIcon(props: { tab: Tab | undefined }) {
  const session = () => {
    const id = props.tab ? sessionIdOf(props.tab) : null;
    if (id === null) return undefined;
    return Object.values(state.sessions)
      .flat()
      .find((s) => s.sessionId === id);
  };
  return (
    <Show when={session()?.model} fallback={<Icon name={(props.tab && getTabKind(props.tab.kind)?.icon) ?? 'file'} size={14} />}>
      <StatusDot harness={session()!.model!} activity={session()!.activity} closed={session()!.closedAt !== null} size={14} />
    </Show>
  );
}

/** 그룹 탭 줄 끝 '+': 이 그룹에 새 탭(세션 · 터미널 · 브라우저 · 모바일 · 모니터)을 연다. */
async function addTab(path: string, gid: string, button: HTMLElement): Promise<void> {
  const device = deviceOf(path);
  if (Object.keys(catalog(device).install).length === 0) await refreshInstall(device);
  const picked = await openMenu(
    button.getBoundingClientRect(),
    [
      {
        id: 'session',
        label: t('shell.addTab.session'),
        children: HARNESSES.map((h) => ({
          id: `session:${h}`,
          label: isMissing(h, device) ? `${harnessName(h)} · ${t('newSession.harness.missing')}` : harnessName(h),
          dot: { harness: h, activity: 'idle' as const },
          disabled: isMissing(h, device),
        })),
      },
      { id: 'terminal', label: t('shell.addTab.terminal') },
      { separator: true },
      { id: 'browser.open', label: t('shell.addTab.browser') },
      { id: 'mobile.open', label: t('shell.addTab.mobile') },
      { id: 'monitor.open', label: t('shell.addTab.monitor') },
    ],
    { probe: 'overlay.tab-add', returnFocus: button },
  );
  if (!picked) return;
  // 열기 명령은 초점 워크스페이스를 따르므로 누른 그룹으로 초점을 먼저 옮긴다. 탭은 잠겨 있어도 누른 그룹에 연다.
  focusGroup(path, gid);
  if (picked.startsWith('session:')) startSession(path, { harness: picked.slice(8) as Harness, prompt: '' }, gid);
  else if (picked === 'terminal') startSession(path, { shell: true }, gid);
  else await runCommand(picked, gid);
}

/** 탭 우클릭 메뉴. anchor는 클릭 자리(또는 키보드면 탭 사각형). */
async function tabMenu(path: string, gid: string, tabId: string, anchor: DOMRect): Promise<void> {
  const tabs = findWorkspace(state, path)?.groups[gid]?.tabs ?? [];
  const i = tabs.findIndex((x) => x.id === tabId);
  const locked = !!findWorkspace(state, path)?.groups[gid]?.locked;
  const closable = (list: readonly Tab[]) => list.some((x) => !isPinnedTab(state, x));
  const picked = await openMenu(anchor, [
    { id: 'close', label: t('shell.menu.close'), keybinding: '⌘W', disabled: !closable(tabs.slice(i, i + 1)) },
    { id: 'others', label: t('shell.menu.closeOthers'), disabled: !closable(tabs.filter((x) => x.id !== tabId)) },
    { id: 'right', label: t('shell.menu.closeRight'), disabled: !closable(tabs.slice(i + 1)) },
    { separator: true },
    { id: 'split-right', label: t('shell.menu.splitRight') },
    { id: 'split-down', label: t('shell.menu.splitDown') },
    { separator: true },
    { id: 'lock', label: t(locked ? 'shell.menu.unlockGroup' : 'shell.menu.lockGroup') },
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
    case 'lock':
      return setGroupLocked(gid, !locked);
  }
}

function TabHead(props: { path: string; gid: string; id: string; dropBefore: boolean; dropAfter: boolean }) {
  const tab = () => findWorkspace(state, props.path)?.groups[props.gid]?.tabs.find((x) => x.id === props.id);
  const active = () => findWorkspace(state, props.path)?.groups[props.gid]?.activeTabId === props.id;
  const agentColor = createMemo(() => {
    const owner = ownerOf(props.id);
    const session = owner && Object.values(state.sessions).flat().find((s) => s.sessionId === owner.sessionId);
    return session?.model ? harnessColor(session.model) : 'transparent';
  });
  const title = () => {
    const x = tab();
    return x ? (getTabKind(x.kind)?.title(x as never) ?? x.title) : '';
  };
  const pinned = () => {
    const x = tab();
    return !!x && isPinnedTab(state, x);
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
    // 탭이 닫히는 그 갱신에서 안쪽 계산이 사라진 탭을 읽어 오류가 나지 않게, 고정된 값(keyed 접근자) 대신 tab()을 읽는다.
    <Show when={tab()}>
      {
        <div
          class="tab"
          classList={{ on: active(), agent: !!ownerOf(props.id), 'drop-before': props.dropBefore, 'drop-after': props.dropAfter }}
          style={{ '--agent-harness': agentColor() }}
          role="tab"
          tabindex={active() ? 0 : -1}
          aria-selected={active()}
          data-probe="card.tab"
          data-tab={props.id}
          onClick={() => focusTab(props.id)}
          onKeyDown={onKey}
          onContextMenu={(e) => {
            e.preventDefault();
            void tabMenu(props.path, props.gid, props.id, new DOMRect(e.clientX, e.clientY, 0, 0));
          }}
          onPointerDown={(e) => startTabDrag(e, props.path, props.id)}
        >
          <TabIcon tab={tab()} />
          <span class="nm" title={title()}>
            {title()}
          </span>
          <Show
            when={!pinned()}
            fallback={
              <span class="x pin" data-probe="card.tab.pin">
                <Icon name="pin" size={13} class="pinned" />
              </span>
            }
          >
            <button
              type="button"
              class="x"
              tabindex={-1}
              aria-label={t('shell.menu.close')}
              data-probe="card.tab.close"
              onPointerDown={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.stopPropagation();
                void requestCloseTabs([props.id]);
              }}
            >
              <Icon name="x" size={14} />
            </button>
          </Show>
        </div>
      }
    </Show>
  );
}
