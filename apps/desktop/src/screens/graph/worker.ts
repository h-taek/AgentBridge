// 배치를 계산하는 웹 워커. 도는 동안의 자리를 중간중간 보낸다. 새 일을 맡기려면 워커를 새로 만든다.
import { createLayout, type LayoutInput } from './layout';

export interface LayoutOutput {
  at: Float32Array;
  done: boolean;
}

/** 자리를 보내는 간격. */
const TELL_EVERY_MS = 80;

self.onmessage = (e: MessageEvent<LayoutInput>) => {
  const layout = createLayout(e.data);
  let more = true;
  while (more) {
    const until = performance.now() + TELL_EVERY_MS;
    while (more && performance.now() < until) more = layout.step();
    const out: LayoutOutput = { at: layout.at, done: !more };
    self.postMessage(out);
  }
  self.close();
};
