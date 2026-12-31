// 모니터 카드의 값이 바뀔 때 숫자 묶음을 이어서 움직인다(spec/02 6.9절: 카드를 다시 만들지 않고 이어서 움직인다).
// 처음 값과 개수가 바뀐 값(조각 · 막대 · 점이 늘거나 줆)은 움직이지 않고 바로 놓는다. 움직임을 줄이라는 시스템 설정이면
// 늘 바로 놓는다.
import { createEffect, createSignal, on, onCleanup } from 'solid-js';
import { useWindow } from '../../ui/windows';

export const TWEEN_MS = 400;

const reduced = () => typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
const ease = (t: number) => 1 - (1 - t) ** 3;

export function tweened(source: () => number[], ms = TWEEN_MS): () => number[] {
  const [shown, setShown] = createSignal<number[]>(source());
  const win = useWindow();
  let frame = 0;
  let host = win();
  const stop = () => {
    if (frame) host.cancelAnimationFrame(frame);
    frame = 0;
  };
  createEffect(
    on(
      source,
      (to) => {
        stop();
        const from = shown();
        if (from.length !== to.length || typeof requestAnimationFrame !== 'function' || reduced()) {
          setShown(to);
          return;
        }
        host = win();
        const start = host.performance.now();
        const step = (now: number) => {
          const t = Math.min(1, (now - start) / ms);
          const k = ease(t);
          setShown(to.map((v, i) => from[i] + (v - from[i]) * k));
          frame = t < 1 ? host.requestAnimationFrame(step) : 0;
        };
        frame = host.requestAnimationFrame(step);
      },
      { defer: true },
    ),
  );
  onCleanup(stop);
  return shown;
}
