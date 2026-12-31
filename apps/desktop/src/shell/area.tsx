// 탭 영역 하나의 자리 재기. 메인 창과 새 창마다 하나다. 칸(Stage.tsx의 GroupView)이 자기 내용 자리(.views)를 알리고, 탭 몸체
// (Bodies.tsx)가 그 사각형을 따라 몸체 층(.bodies)에 놓인다.
import { createContext, createSignal, onCleanup, onMount, useContext, type Accessor, type JSX } from 'solid-js';
import { useWindow, type AppWindow, type WindowId } from '../ui/windows';

export interface Rect {
  left: number;
  top: number;
  width: number;
  height: number;
  radius: string;
}

export interface Area {
  /** 칸 id → 몸체 층 기준 사각형. */
  rects: Accessor<ReadonlyMap<string, Rect>>;
  /** 몸체 층. 아직 그려지지 않았으면 undefined. */
  layer: Accessor<HTMLElement | undefined>;
  /** 칸의 내용 자리를 알린다. 부른 컴포넌트가 사라지면 뺀다. */
  slot(gid: string, el: HTMLElement): void;
  /** 자리를 곧 다시 잰다(크기가 그대로인 이동은 ResizeObserver가 모른다). */
  schedule(): void;
}

const [areas, setAreas] = createSignal<ReadonlyMap<WindowId, Area>>(new Map());
export const areaOf = (id: WindowId): Area | undefined => areas().get(id);

const AreaContext = createContext<Area>();
export const useArea = (): Area => useContext(AreaContext)!;

function createArea(win: AppWindow): Area & { mount(el: HTMLElement): void } {
  const slots = new Map<string, HTMLElement>();
  const [rects, setRects] = createSignal<ReadonlyMap<string, Rect>>(new Map());
  const [layer, setLayer] = createSignal<HTMLElement>();
  let measuring = false;
  // ResizeObserver 콜백은 배치 뒤·그리기 전에 불리므로 그 자리에서 재면 바뀐 좌표가 같은 프레임에 그려진다.
  const observer = typeof win.ResizeObserver === 'undefined' ? null : new win.ResizeObserver(() => measure());

  function schedule(): void {
    if (measuring) return;
    measuring = true;
    const run = () => {
      measuring = false;
      measure();
    };
    if (typeof win.requestAnimationFrame === 'function') win.requestAnimationFrame(run);
    else setTimeout(run, 0);
  }

  /** 자리마다 몸체 층 기준 사각형. 나란히 띄운 카드의 아래 모서리에 닿으면 그 모서리를 카드처럼 둥글린다. */
  function measure(): void {
    const base = layer()?.getBoundingClientRect();
    if (!base) return;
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

  return {
    rects,
    layer,
    schedule,
    slot(gid, el) {
      slots.set(gid, el);
      observer?.observe(el);
      schedule();
      onCleanup(() => {
        if (slots.get(gid) === el) slots.delete(gid);
        observer?.unobserve(el);
        schedule();
      });
    },
    mount(el) {
      setLayer(el);
      observer?.observe(el);
      win.addEventListener('resize', schedule);
      schedule();
      onCleanup(() => {
        setLayer(undefined);
        observer?.disconnect();
        win.removeEventListener('resize', schedule);
      });
    },
  };
}

/** 탭 영역 하나: 칸(children) 위에 몸체 층을 얹는다. `over`는 몸체보다 위에 그릴 것(놓을 자리 표시)이다. */
export function AreaView(props: { window: WindowId; over: JSX.Element; dragging: boolean; children: JSX.Element }) {
  const area = createArea(useWindow()());
  setAreas((m) => new Map(m).set(props.window, area));
  onCleanup(() =>
    setAreas((m) => {
      if (m.get(props.window) !== area) return m;
      const next = new Map(m);
      next.delete(props.window);
      return next;
    }),
  );
  let layer!: HTMLDivElement;
  onMount(() => area.mount(layer));
  return (
    <AreaContext.Provider value={area}>
      {props.children}
      <div ref={layer} class="bodies" classList={{ dragging: props.dragging }} />
      <div class="bodies">{props.over}</div>
    </AreaContext.Provider>
  );
}
