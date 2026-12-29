// 배치를 계산하는 웹 워커. 처음 배치와, 점을 끄는 동안의 움직임을 맡는다. 나아갈 것이 없으면 쉰다. 다른 그래프를 맡기려면 워커를 새로
// 만든다.
import { createLayout, type Layout, type LayoutInput } from './layout';

export type LayoutRequest = { start: LayoutInput } | { hold: { index: number; x: number; y: number } } | { release: true };

export interface LayoutOutput {
  at: Float32Array;
  /** 나아갈 것이 없다. */
  done: boolean;
}

/** 화면 한 장의 시간. 이보다 자주 보내지 않는다. */
const FRAME_MS = 16;
/** 처음 배치가 한 장에 나아가는 횟수. 퍼지는 모습이 보이게 한다. */
const STEPS = 3;

let layout: Layout | null = null;
let timer: ReturnType<typeof setTimeout> | null = null;
let dragging = false;

function run(): void {
  timer = null;
  if (!layout) return;
  const began = performance.now();
  let more = true;
  // 파일이 많아 한 번이 오래 걸리면 한 번마다 보낸다.
  for (let n = 0; more && n < (dragging ? 1 : STEPS) && (n === 0 || performance.now() - began < FRAME_MS / 2); n++) more = layout.step();
  const out: LayoutOutput = { at: layout.at, done: !more };
  self.postMessage(out);
  if (more) timer = setTimeout(run, Math.max(0, FRAME_MS - (performance.now() - began)));
}

self.onmessage = (e: MessageEvent<LayoutRequest>) => {
  const m = e.data;
  if ('start' in m) layout = createLayout(m.start);
  else if ('hold' in m) {
    layout?.hold(m.hold.index, m.hold.x, m.hold.y);
    dragging = true;
  } else layout?.release();
  timer ??= setTimeout(run, 0);
};
