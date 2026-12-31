// 화면 바닥의 캐릭터들(목업 03 .floor). 보드 캐릭터를 3배로 그리고 8fps로 움직인다.
import { For, onCleanup, onMount } from 'solid-js';
import { drawSprite, type SpriteHarness, type SpriteState, type StatePalette } from '../../../../../packages/ui/src/board/boardSprites.ts';
import type { Hat } from '../../../../../packages/ui/src/board/boardHats.ts';

interface Figure {
  harness: SpriteHarness;
  state: SpriteState;
  hat: Hat;
}

const fig = (harness: SpriteHarness, state: SpriteState, shape: Hat['shape'], color: string): Figure => ({
  harness,
  state,
  hat: { shape, color },
});

/** 목업 03의 세 무리. */
const GANGS: Figure[][] = [
  [fig('claude', 'running', 'beanie', '#ffd166'), fig('codex', 'running', 'cap', '#4cc9f0'), fig('agy', 'idle', 'top', '#f72585')],
  [fig('agy', 'running', 'bow', '#ff8c42'), fig('claude', 'idle', 'top', '#4cc9f0')],
  [fig('codex', 'done', 'beanie', '#9b5de5'), fig('claude', 'running', 'bow', '#06d6a0')],
];

const PALETTE: StatePalette = { run: '#5cc8ff', wait: '#ff5f57', done: 'transparent', quiet: '#f2b544', idle: '#8c92a6', fail: '#ff5f57' };
const FRAME_MS = 125;

export function Floor() {
  let root!: HTMLDivElement;
  onMount(() => {
    const canvases = [...root.querySelectorAll<HTMLCanvasElement>('canvas.sprite')];
    const figures = GANGS.flat();
    let frame = 0;
    const draw = () => {
      canvases.forEach((cv, i) => {
        const ctx = cv.getContext('2d');
        if (!ctx) return;
        ctx.setTransform(1, 0, 0, 1, 0, 0);
        ctx.clearRect(0, 0, cv.width, cv.height);
        ctx.setTransform(3, 0, 0, 3, 0, 30);
        drawSprite(ctx, figures[i].harness, figures[i].state, frame, PALETTE, figures[i].hat);
      });
    };
    draw();
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const timer = setInterval(() => {
      frame++;
      draw();
    }, FRAME_MS);
    onCleanup(() => clearInterval(timer));
  });
  return (
    <div ref={root} class="floor" data-probe="new-session.floor" aria-hidden="true">
      <For each={GANGS}>
        {(gang) => (
          <div class="gang">
            <For each={gang}>{() => <canvas class="sprite" width="78" height="120" />}</For>
          </div>
        )}
      </For>
    </div>
  );
}
