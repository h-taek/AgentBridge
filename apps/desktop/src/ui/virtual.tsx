// 긴 목록에서 보이는 만큼만 그린다(diff 탭의 줄, 큰 md 미리보기의 토막, 셀이 많은 노트북). 웹 엔진이 그릴 수 있는 요소의 높이에는 끝이 있어
// (2^25px) 그보다 긴 목록은 스크롤 자리를 줄여서 잇는다: 양 끝 가까이에서는 1px이 1px이고, 가운데서는 스크롤 막대 1px이 여러 px이다. 휠은
// 어디서나 1px씩 움직인다.
import { batch, createEffect, createMemo, createSignal, For, on, onCleanup, onMount, type JSX, untrack } from 'solid-js';
import { onResize, useWindow } from './windows';

/** 실제로 두는 가장 큰 높이. */
const MOST = 8_000_000;
/** 양 끝에서 그대로 움직이는 구간. */
const EDGE = 200_000;
/** 제자리에서 이만큼 벗어나면 스크롤 자리를 다시 맞춘다. */
const DRIFT = 50_000;

/** 목록의 자리(`y`, 전체 `total`px)와 스크롤 자리(`MOST`px 안)를 오간다. `view`는 보이는 높이다. */
export function scale(total: number, view: number, most = MOST, edge = EDGE) {
  if (total <= most) return { height: total, toScroll: (y: number) => y, toList: (s: number) => s };
  // 양 끝 구간을 뺀 가운데의 길이.
  const [list, scroll] = [total - view - 2 * edge, most - view - 2 * edge];
  const map = (at: number, from: number, to: number) => (at <= edge ? at : at >= edge + from ? to + edge + (at - edge - from) : edge + ((at - edge) / from) * to);
  return { height: most, toScroll: (y: number) => map(y, list, scroll), toList: (s: number) => map(s, scroll, list) };
}

/** 항목들의 자리. */
export interface Layout {
  count: number;
  total: number;
  topOf(i: number): number;
  /** `y`에 걸친 항목. */
  at(y: number): number;
}

/** 그려 봐야 높이를 아는 항목들. 그리기 전에는 어림값을 쓴다. */
export class Measured implements Layout {
  /** 펜윅 나무: 앞에서부터의 높이 합을 로그 시간에 구하고 고친다. */
  private readonly sums: Float64Array;
  private readonly heights: Float64Array;
  total = 0;

  constructor(
    readonly count: number,
    guess: (i: number) => number,
  ) {
    this.sums = new Float64Array(count + 1);
    this.heights = new Float64Array(count);
    for (let i = 0; i < count; i++) this.set(i, guess(i));
  }

  heightOf(i: number): number {
    return this.heights[i];
  }

  set(i: number, height: number): void {
    const by = height - this.heights[i];
    this.heights[i] = height;
    this.total += by;
    for (let k = i + 1; k <= this.count; k += k & -k) this.sums[k] += by;
  }

  topOf(i: number): number {
    let sum = 0;
    for (let k = i; k > 0; k -= k & -k) sum += this.sums[k];
    return sum;
  }

  at(y: number): number {
    let i = 0;
    for (let step = 1 << (31 - Math.clz32(this.count || 1)); step > 0; step >>= 1) {
      if (i + step <= this.count && this.sums[i + step] <= y) {
        i += step;
        y -= this.sums[i];
      }
    }
    return Math.min(i, this.count - 1);
  }
}

/** 보이는 곳 위아래로 더 그려 두는 높이. */
const AROUND = 600;

export interface VirtualHandle {
  /** `i`번째 항목이 맨 위에 오게 한다. */
  reveal(i: number): void;
  /** 맨 위에 보이는 자리와, 그 자리를 옮기는 일(`layout`의 px). */
  top(): number;
  go(y: number): void;
}

/**
 * `layout`의 항목 가운데 보이는 것만 `children`으로 그린다. 스크롤은 `scroller`가 한다. `whole`이면 모두 그린다(짧은 목록 — 끌어서 고르기와
 * 복사가 목록 전체에 닿는다). `measure`면 그린 높이를 재서 `layout`(Measured)에 되돌려 넣는다.
 */
export function Virtual(props: {
  scroller: HTMLElement;
  layout: Layout;
  whole: boolean;
  measure?: (i: number, height: number) => void;
  onShown?: (from: number, to: number) => void;
  ref?: (handle: VirtualHandle) => void;
  children: (i: number) => JSX.Element;
}) {
  let host!: HTMLDivElement;
  const [view, setView] = createSignal(800);
  const [top, setTop] = createSignal(0);
  /** 목록의 자리 − 스크롤 자리. */
  const [offset, setOffset] = createSignal(0);
  const [resized, setResized] = createSignal(0);
  const scaled = createMemo(() => (resized(), scale(props.layout.total, view())));
  /** 목록 앞에 있는 것(안내 줄 등)의 높이. */
  const before = () => host.getBoundingClientRect().top - props.scroller.getBoundingClientRect().top + props.scroller.scrollTop;
  const most = () => Math.max(0, props.layout.total - view());

  /** 목록의 `y`가 맨 위에 오게 한다. */
  const go = (y: number) => {
    const to = Math.min(Math.max(0, y), most());
    const s = Math.round(scaled().toScroll(to));
    batch(() => {
      setTop(to);
      setOffset(to - s);
    });
    last = s;
    if (Math.abs(props.scroller.scrollTop - before() - s) > 0.5) props.scroller.scrollTop = s + before();
  };

  let last = 0;
  const onScroll = () => {
    const s = props.scroller.scrollTop - before();
    const by = s - last;
    if (by === 0) return;
    last = s;
    if (props.layout.total <= scaled().height) return void batch(() => (setOffset(0), setTop(Math.max(0, s))));
    // 막대를 끌거나 멀리 건너뛰었다.
    if (Math.abs(by) > 4 * view()) return go(scaled().toList(s));
    const y = Math.min(Math.max(0, top() + by), most());
    if (Math.abs(scaled().toScroll(y) - s) > DRIFT || s <= 0 || s >= scaled().height - view()) return go(y);
    setTop(y);
  };

  const range = createMemo(
    () => {
      resized();
      const { layout } = props;
      if (layout.count === 0) return [0, 0];
      if (props.whole) return [0, layout.count];
      return [layout.at(Math.max(0, top() - AROUND)), layout.at(Math.min(layout.total, top() + view() + AROUND)) + 1];
    },
    undefined,
    { equals: (a, b) => a[0] === b[0] && a[1] === b[1] },
  );
  const shown = createMemo(() => Array.from({ length: range()[1] - range()[0] }, (_, k) => range()[0] + k));
  createEffect(() => props.onShown?.(range()[0], range()[1]));

  // 항목의 높이를 재고, 보이는 곳 위의 것이 바뀌면 보던 것이 밀리지 않게 그만큼 옮긴다.
  const rows = new Map<Element, number>();
  const onSizes: ResizeObserverCallback = (entries) => {
    if (props.whole) return;
    const anchor = props.layout.at(top());
    const inside = top() - props.layout.topOf(anchor);
    let changed = false;
    for (const e of entries) {
      const i = rows.get(e.target);
      const height = (e.target as HTMLElement).offsetHeight;
      if (i === undefined || height === 0) continue;
      changed = true;
      props.measure!(i, height);
    }
    if (!changed) return;
    setResized((n) => n + 1);
    go(props.layout.topOf(anchor) + inside);
  };
  const win = useWindow();
  let sizes = new (untrack(win).ResizeObserver)(onSizes);
  // 다른 창으로 옮겨지면 그 창의 것으로 다시 잰다.
  createEffect(
    on(
      win,
      (w) => {
        sizes.disconnect();
        sizes = new w.ResizeObserver(onSizes);
        for (const el of rows.keys()) sizes.observe(el);
      },
      { defer: true },
    ),
  );
  onResize(
    () => props.scroller,
    () => props.scroller.clientHeight > 0 && setView(props.scroller.clientHeight),
  );

  onMount(() => {
    const el = props.scroller;
    if (el.clientHeight > 0) setView(el.clientHeight);
    el.addEventListener('scroll', onScroll, { passive: true });
    onCleanup(() => {
      sizes.disconnect();
      el.removeEventListener('scroll', onScroll);
    });
    props.ref?.({
      reveal: (i) => {
        if (props.whole) host.querySelector(`[data-row="${i}"]`)?.scrollIntoView({ block: 'start' });
        else go(props.layout.topOf(i));
      },
      top,
      go,
    });
  });
  // 목록이 바뀌면 보던 자리를 새 길이 안으로 맞춘다.
  createEffect(
    on(
      () => props.layout,
      () => {
        if (props.whole) return;
        go(top());
        if (!props.measure) return;
        // 새 목록은 높이를 어림값으로 시작한다. 이미 그린 항목은 크기가 그대로라 알림이 오지 않으므로 다시 재게 한다.
        sizes.disconnect();
        for (const el of rows.keys()) sizes.observe(el);
      },
      { defer: true },
    ),
  );

  return (
    <div ref={host} style={props.whole ? {} : { position: 'relative', height: `${scaled().height}px` }}>
      <div style={props.whole ? {} : { position: 'absolute', left: 0, right: 0, top: `${(resized(), props.layout.topOf(range()[0])) - offset()}px` }}>
        <For each={shown()}>
          {(i) => (
            <div
              data-row={i}
              ref={(el) => {
                if (!props.measure) return;
                rows.set(el, i);
                sizes.observe(el);
                onCleanup(() => (rows.delete(el), sizes.unobserve(el)));
              }}
            >
              {props.children(i)}
            </div>
          )}
        </For>
      </div>
    </div>
  );
}
