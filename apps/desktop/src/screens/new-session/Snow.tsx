// 눈 내리기(목업 03 #snow를 옮겼다). 3px 칸 단위이고, 입력 칸 윗변과 창 바닥에 쌓인 눈은 정해진 모양으로 고정이며
// 떨어지는 눈송이는 거기 닿으면 사라진다. 움직임을 줄이는 설정이면 한 장만 그린다.
import { onCleanup, onMount } from 'solid-js';

const P = 3;
const FLAKES = 140;

interface Flake {
  x: number;
  y: number;
  v: number;
  ph: number;
  a: number;
}

export function Snow(props: { host: () => HTMLElement | undefined; box: () => HTMLElement | undefined }) {
  let cv!: HTMLCanvasElement;
  onMount(() => {
    const host = props.host();
    const box = props.box();
    const ctx = cv.getContext('2d');
    if (!host || !box || !ctx) return;
    let W = 0;
    let H = 0;
    let floor: number[] = [];
    let top: number[] = [];
    let boxL = 0;
    let boxR = 0;
    let boxY = 0;
    const flakes: Flake[] = [];

    const layout = () => {
      const r = host.getBoundingClientRect();
      const b = box.getBoundingClientRect();
      const dpr = devicePixelRatio || 1;
      W = Math.round(r.width);
      H = Math.round(r.height);
      cv.width = W * dpr;
      cv.height = H * dpr;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      const n = Math.ceil(W / P);
      if (floor.length !== n) {
        floor = Array.from({ length: n }, (_, i) =>
          5 + Math.round(1.8 + Math.sin(i / 9) * 1.4 + Math.sin(i / 23) * 1.6 + Math.sin(i / 4.1) * 0.5),
        );
      }
      boxL = Math.ceil((b.left - r.left + 22) / P);
      boxR = Math.floor((b.right - r.left - 22) / P);
      boxY = Math.round(b.top - r.top);
      const len = boxR - boxL;
      if (top.length !== len) {
        top = Array.from({ length: Math.max(0, len) }, (_, i) => {
          const h = Math.max(1, Math.round(2.2 + Math.sin(i / 7) * 1.1 + Math.sin(i / 17) * 0.8 + Math.sin(i / 3.3) * 0.35));
          const d = Math.min(i, len - 1 - i);
          return Math.min(h, Math.floor(d / 2.5));
        });
      }
    };
    const spawn = (y: number): Flake => ({
      x: Math.random() * W,
      y,
      v: 18 + Math.random() * 34,
      ph: Math.random() * 6.3,
      a: 0.55 + Math.random() * 0.45,
    });
    const step = (dt: number) => {
      while (flakes.length < FLAKES) flakes.push(spawn(W ? Math.random() * H : -6));
      for (let k = flakes.length - 1; k >= 0; k--) {
        const f = flakes[k];
        f.y += f.v * dt;
        f.ph += dt;
        f.x += Math.sin(f.ph * 1.3) * 12 * dt;
        const c = Math.floor(f.x / P);
        const t = c - boxL;
        if (t >= 0 && t < top.length && f.y >= boxY - top[t] * P - P && f.y < boxY + 6) flakes[k] = spawn(-6);
        else if (c >= 0 && c < floor.length && f.y >= H - floor[c] * P - P) flakes[k] = spawn(-6);
        else if (f.x < -10 || f.x > W + 10) flakes[k] = spawn(-6);
      }
    };
    // 쌓인 눈은 칸마다 따로 칠하지 않고 한 경로로 한 번에 칠한다. 화면 배율(예: 110%)에서는 3px 칸이 기기 픽셀 경계에
    // 맞지 않아, 칸마다 칠하면 칸 사이에 흐린 세로줄이 남는다.
    const pile = (a: number[], x0: number, y0: number) => {
      const body = new Path2D();
      const cap = new Path2D();
      for (let i = 0; i < a.length; i++) {
        if (!a[i]) continue;
        const x = (x0 + i) * P;
        const h = a[i] * P;
        body.rect(x, y0 - h, P, h);
        cap.rect(x, y0 - h, P, P);
      }
      ctx.fillStyle = '#dfe6f0';
      ctx.fill(body);
      ctx.fillStyle = '#ffffff';
      ctx.fill(cap);
    };
    const draw = () => {
      ctx.clearRect(0, 0, W, H);
      for (const f of flakes) {
        ctx.globalAlpha = f.a;
        ctx.fillStyle = '#f4f7ff';
        ctx.fillRect(Math.round(f.x / P) * P, Math.round(f.y / P) * P, P, P);
      }
      ctx.globalAlpha = 1;
      pile(floor, 0, H);
      pile(top, boxL, boxY);
    };

    let last = performance.now();
    let raf = 0;
    const frame = (now: number) => {
      const dt = Math.min(0.05, (now - last) / 1000);
      last = now;
      step(dt);
      draw();
      raf = requestAnimationFrame(frame);
    };
    layout();
    const ro = new ResizeObserver(() => {
      layout();
      if (!raf) draw();
    });
    ro.observe(host);
    ro.observe(box);
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) {
      step(0);
      draw();
    } else raf = requestAnimationFrame(frame);
    onCleanup(() => {
      cancelAnimationFrame(raf);
      ro.disconnect();
    });
  });
  return <canvas ref={cv} class="snow" data-probe="new-session.snow" aria-hidden="true" />;
}
