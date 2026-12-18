// 모니터 탭 몸체(spec/02 6.9절, 목업 10 모니터). 탭의 워크스페이스 id로 `monitor.list`를 읽고, `monitor.changed`가 그
// 워크스페이스 것이면 다시 읽는다. 이벤트에는 항목이 없어 다시 읽는 것이 맞다. core 다시 붙기(onReady)에도 다시 읽는다.
// 늦게 돌아온 옛 응답은 버린다(요청 순번). 워크스페이스가 연결되지 않았으면(id 없음) 요청 없이 빈 상태다.
// 항목은 키로 이어 붙인다(reconcile): 같은 키의 카드는 다시 만들지 않고 값만 바뀐다.
// 카드는 칸 판에 놓인다(layout.ts). 카드를 끌면 옮기고, 오른쪽 아래 손잡이를 끌면 칸 단위로 크기를 바꾼다. 끄는 동안
// 다른 카드가 비켜나는 모습을 보이고, 놓으면 배치를 기억한다.
import { For, Match, Show, Switch, createEffect, createMemo, createSignal, on, onCleanup, onMount, untrack } from 'solid-js';
import { createStore, reconcile } from 'solid-js/store';
import type { MonitorItem } from '@agentbridge/ui/protocol';
import { on as onEvent, onReady, request } from '../../core/client';
import { t } from '../../i18n';
import { findWorkspace } from '../../state/actions';
import type { Tab } from '../../state/model';
import { errorText, state } from '../../state/store';
import { MonitorCard } from './Cards';
import { CELL, GAP, arrange, columnsFor, loadLayout, offset, rowsOf, saveLayout, span, type Tile } from './layout';
import type { MonitorData } from './model';
import './monitor.css';

type View = { kind: 'loading' } | { kind: 'ready' } | { kind: 'error'; message: string };

/** 상대 시각('N분 전')을 새로 그리는 간격. 읽지 않아도 시간은 흐른다. */
const TICK_MS = 30_000;
/** 이만큼 움직여야 끌기로 본다(누르기만 한 것과 가른다). */
const DRAG_PX = 4;

/** 끄는 중: 옮기기는 카드가 손을 따라 떠 있고(float), 크기 바꾸기는 칸에 붙은 채 커진다. `tile`은 놓일 자리. */
type Drag = { key: string; mode: 'move' | 'resize'; tile: Tile; float?: { left: number; top: number } };

export function MonitorBody(props: { tab: Tab & { data: MonitorData }; visible: boolean; focused: boolean }) {
  const workspaceId = () => findWorkspace(state, props.tab.data.path)?.workspaceId ?? null;
  const [view, setView] = createSignal<View>({ kind: 'loading' });
  const [store, setStore] = createStore<{ items: MonitorItem[] }>({ items: [] });
  /** 상대 시각의 기준. 읽을 때와 TICK_MS마다 새로 잡는다. */
  const [now, setNow] = createSignal(Date.now());
  const [width, setWidth] = createSignal(0);
  // 탭의 경로는 탭이 사는 동안 바뀌지 않는다(탭 id가 경로다).
  // eslint-disable-next-line solid/reactivity
  const [saved, setSaved] = createSignal(loadLayout(props.tab.data.path));
  const [drag, setDrag] = createSignal<Drag | null>(null);
  let seq = 0;

  const load = async (id: string) => {
    const mine = ++seq;
    try {
      const r = await request('monitor.list', { workspaceId: id });
      if (mine === seq) {
        setNow(Date.now());
        setStore('items', reconcile(r.items, { key: 'key' }));
        setView({ kind: 'ready' });
      }
    } catch (e) {
      if (mine === seq) setView({ kind: 'error', message: errorText(e) });
    }
  };

  const reload = () => {
    const id = workspaceId();
    if (id !== null) void load(id);
  };

  createEffect(
    on(workspaceId, (id) => {
      seq++;
      if (id === null) {
        setStore('items', []);
        setView({ kind: 'ready' });
      } else {
        setView({ kind: 'loading' });
        void load(id);
      }
    }),
  );

  // 이벤트·재연결 콜백은 화면을 그리는 흐름 밖에서 불리므로 반응성 추적 밖에서 읽는다.
  const offs = [
    onEvent('monitor.changed', (p) =>
      untrack(() => {
        if (p.workspaceId === workspaceId()) reload();
      }),
    ),
    onReady(() => untrack(reload)),
  ];
  const tick = setInterval(() => setNow(Date.now()), TICK_MS);
  onCleanup(() => {
    offs.forEach((off) => off());
    clearInterval(tick);
  });

  const cols = () => columnsFor(width());
  const tiles = createMemo(() => {
    const d = drag();
    return arrange(store.items, saved(), cols(), d ? { key: d.key, tile: d.tile } : undefined);
  });

  const failed = () => {
    const v = view();
    return v.kind === 'error' ? v.message : null;
  };
  const ready = () => view().kind === 'ready';

  let board: HTMLDivElement | undefined;
  const watchWidth = (el: HTMLDivElement) => {
    // 가려진 동안(폭 0)은 재지 않는다: 한 열로 다시 채웠다가 보일 때 제자리로 움직이는 일이 없게.
    // 안쪽 여백을 뺀 폭이 판이 쓸 수 있는 폭이다.
    const measure = () => {
      const c = getComputedStyle(el);
      const inner = el.clientWidth - parseFloat(c.paddingLeft) - parseFloat(c.paddingRight);
      if (inner > 0) setWidth(inner);
    };
    measure();
    if (typeof ResizeObserver !== 'function') return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    onCleanup(() => ro.disconnect());
  };

  /** 카드 끌기 · 크기 바꾸기. 놓으면 그때의 배치 전부를 기억한다. */
  const startDrag = (e: PointerEvent, key: string, mode: Drag['mode']) => {
    if (e.button !== 0) return;
    const start = tiles()[key];
    if (!start) return;
    const el = e.currentTarget as HTMLElement;
    const [x0, y0] = [e.clientX, e.clientY];
    let active = false;
    const move = (ev: PointerEvent) => {
      const [dx, dy] = [ev.clientX - x0, ev.clientY - y0];
      if (!active) {
        if (Math.hypot(dx, dy) < DRAG_PX) return;
        active = true;
        el.setPointerCapture?.(ev.pointerId);
      }
      const unit = CELL + GAP;
      if (mode === 'move') {
        const left = offset(start.x) + dx;
        const top = offset(start.y) + dy;
        const x = Math.max(0, Math.round(left / unit));
        const y = Math.max(0, Math.round(top / unit));
        setDrag({ key, mode, tile: { ...start, x, y }, float: { left, top } });
      } else {
        const w = Math.max(1, Math.round((span(start.w) + dx + GAP) / unit));
        const h = Math.max(1, Math.round((span(start.h) + dy + GAP) / unit));
        setDrag({ key, mode, tile: { ...start, w, h } });
      }
    };
    const up = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', up);
      if (!active) return;
      const placed = tiles();
      setDrag(null);
      setSaved(placed);
      saveLayout(props.tab.data.path, placed);
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', up);
    e.preventDefault();
  };

  onMount(() => {
    if (board) watchWidth(board);
  });

  return (
    <div class="mon-root" data-probe="monitor.body" data-visible={props.visible} data-focused={props.focused}>
      <Switch>
        <Match when={failed()}>
          {(message) => <div class="mon-empty" data-probe="monitor.error">{t('monitor.loadFailed', [message()])}</div>}
        </Match>
        <Match when={ready() && store.items.length === 0}>
          <div class="mon-empty" data-probe="monitor.empty">{t('monitor.empty')}</div>
        </Match>
      </Switch>
      <div class="mon" data-probe="monitor.list" hidden={!ready() || store.items.length === 0} ref={board}>
        <div class="mboard" style={{ width: `${span(cols())}px`, height: `${span(rowsOf(tiles()))}px` }}>
          <Show when={drag()}>
            {(d) => {
              const at = () => tiles()[d().key];
              return (
                <Show when={at()}>
                  {(tl) => (
                    <div
                      class="mslot"
                      style={{
                        left: `${offset(tl().x)}px`,
                        top: `${offset(tl().y)}px`,
                        width: `${span(tl().w)}px`,
                        height: `${span(tl().h)}px`,
                      }}
                    />
                  )}
                </Show>
              );
            }}
          </Show>
          {/* 판 폭을 잰 뒤에 그린다: 한 열로 그렸다가 제 크기로 늘어나는 움직임이 없게. */}
          <Show when={width() > 0}>
            <For each={store.items}>
              {(item) => {
                const tile = () => tiles()[item.key];
                const floating = () => {
                  const d = drag();
                  return d && d.key === item.key && d.mode === 'move' ? d.float! : null;
                };
                const box = () => {
                  const tl = tile();
                  if (!tl) return {};
                  const f = floating();
                  return {
                    left: `${f ? f.left : offset(tl.x)}px`,
                    top: `${f ? f.top : offset(tl.y)}px`,
                    width: `${span(tl.w)}px`,
                    height: `${span(tl.h)}px`,
                  };
                };
                return (
                  <div
                    class="mtile"
                    classList={{ lifted: drag()?.key === item.key }}
                    style={box()}
                    data-probe="monitor.tile"
                    data-key={item.key}
                    onPointerDown={(e) => startDrag(e, item.key, 'move')}
                  >
                    <MonitorCard item={item} now={now()} />
                    <span
                      class="rsz"
                      data-probe="monitor.tile.resize"
                      title={t('monitor.resize')}
                      onPointerDown={(e) => {
                        e.stopPropagation();
                        startDrag(e, item.key, 'resize');
                      }}
                    />
                  </div>
                );
              }}
            </For>
          </Show>
        </div>
      </div>
    </div>
  );
}
