// 열린 창 보드 웹뷰 (0.10.0). 익스텐션 번들과 따로 out/boardWebview.js(IIFE)로 나가고 boardView가 싣는다.
//
// 호스트가 한 판(창 목록)을 보내면 고정 크기 카드를 뱀 순서로 깔고 워크스페이스마다 박스를 두른다.
// 카드를 누르면 호스트에 어느 카드인지만 알린다 — 어디로 갈지는 호스트가 정한다.

import { layoutBoard, BOARD_GEOMETRY, CARD_CONTENT, SPRITE_W, SPRITE_H, type Rect } from './boardLayout';
import { drawSprite, type SpriteHarness, type SpriteState, type StatePalette } from './boardSprites';
import { hatFor, type Hat } from './boardHats';

// 호스트의 BoardWindowView와 같은 모양. 그 모듈은 node 쪽 의존을 끌고 와 여기서 import하지 않는다.
interface CardData {
  sessionId: string;
  name: string;
  model: SpriteHarness;
  activity: 'idle' | 'running' | 'done' | 'unknown' | 'waiting';
  /** 탭이 닫힌 세션이다. */
  closed: boolean;
  timeAgo: string;
}
interface WindowData {
  workspaceId: string;
  title: string;
  cards: CardData[];
}
type HostMessage = { type: 'board'; windows: WindowData[] };

declare function acquireVsCodeApi(): { postMessage(msg: unknown): void };

const vscode = acquireVsCodeApi();
const SVG_NS = 'http://www.w3.org/2000/svg';
const FRAME_MS = 125; // 8fps

const root = document.getElementById('board') as HTMLDivElement;
const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)');

let windows: WindowData[] = [];
/** 마지막으로 깐 폭. */
let laidWidth = 0;
let frame = 0;
let timer: number | undefined;
let colors: StatePalette | undefined;
const sprites: Array<{ ctx: CanvasRenderingContext2D; harness: SpriteHarness; state: SpriteState; hat: Hat }> = [];

function spriteState(c: CardData): SpriteState {
  if (c.closed) return 'closed';
  return c.activity === 'unknown' ? 'quiet' : c.activity;
}

function palette(): StatePalette {
  const cs = getComputedStyle(document.documentElement);
  const v = (name: string): string => cs.getPropertyValue(name).trim();
  return { run: v('--board-run'), wait: v('--board-wait'), done: v('--board-done'), quiet: v('--board-quiet'), idle: v('--board-idle') };
}

// 색은 읽어 두고 테마가 바뀔 때만 다시 읽는다. 매 프레임 getComputedStyle을 부르지 않는다.
function drawAll(): void {
  colors ??= palette();
  for (const s of sprites) drawSprite(s.ctx, s.harness, s.state, frame, colors, s.hat);
}

function rect(a: Rect, cls: string): SVGRectElement {
  const r = document.createElementNS(SVG_NS, 'rect');
  r.setAttribute('x', String(a[0]));
  r.setAttribute('y', String(a[1]));
  r.setAttribute('width', String(a[2]));
  r.setAttribute('height', String(a[3]));
  r.setAttribute('class', cls);
  return r;
}

function card(c: CardData, workspaceId: string, x: number, y: number): HTMLButtonElement {
  const g = BOARD_GEOMETRY;
  const b = document.createElement('button');
  b.type = 'button';
  b.className = c.closed ? 'card closed' : c.activity === 'waiting' ? 'card wait' : 'card';
  b.dataset.key = `${workspaceId}/${c.sessionId}`;
  b.title = c.name;
  b.style.left = `${x}px`;
  b.style.top = `${y}px`;
  b.style.width = `${g.cardW}px`;
  b.style.height = `${g.cardH}px`;
  const k = CARD_CONTENT;
  // 테두리는 CSS가 계단 모서리로 그린다(바깥 면 = 테두리 색, ::before = 안쪽 면). 여백은 테두리 안쪽부터다.
  b.style.padding = `${k.border + k.pad}px`;
  b.addEventListener('click', () => vscode.postMessage({ type: 'open', workspaceId, sessionId: c.sessionId }));

  const canvas = document.createElement('canvas');
  canvas.width = SPRITE_W;
  canvas.height = SPRITE_H;
  canvas.style.width = `${SPRITE_W * k.spriteScale}px`;
  canvas.style.height = `${SPRITE_H * k.spriteScale}px`;
  canvas.setAttribute('aria-hidden', 'true');
  const ctx = canvas.getContext('2d');
  if (ctx) sprites.push({ ctx, harness: c.model, state: spriteState(c), hat: hatFor(c.sessionId) });

  const name = document.createElement('span');
  name.className = 'name';
  name.textContent = c.name;
  name.style.fontSize = `${k.nameSize}px`;
  name.style.lineHeight = `${k.nameLine}px`;
  // 경과 시간은 왼쪽 위 구석에 겹쳐 놓는다.
  const time = document.createElement('span');
  time.className = 'time';
  time.textContent = c.timeAgo;
  time.style.fontSize = `${k.timeSize}px`;
  time.style.left = `${k.border + k.pad + 1}px`;
  time.style.top = `${k.border + k.pad + 1}px`;

  b.append(canvas, name, time);
  return b;
}

function render(): void {
  const focusedKey = (document.activeElement as HTMLElement | null)?.dataset?.key;
  laidWidth = document.body.clientWidth;
  const layout = layoutBoard(
    windows.map((w) => w.cards.length),
    laidWidth,
  );
  sprites.length = 0;
  root.replaceChildren();
  root.style.width = `${layout.width}px`;
  root.style.height = `${layout.height}px`;

  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('width', String(layout.width));
  svg.setAttribute('height', String(layout.height));
  svg.setAttribute('shape-rendering', 'crispEdges');
  svg.setAttribute('aria-hidden', 'true');
  for (const box of layout.boxes) for (const a of box.outer) svg.appendChild(rect(a, 'edge'));
  for (const box of layout.boxes) for (const a of box.inner) svg.appendChild(rect(a, 'fill'));
  for (const box of layout.boxes) for (const a of box.notch) svg.appendChild(rect(a, 'clear'));
  for (const box of layout.boxes) for (const a of box.step) svg.appendChild(rect(a, 'edge'));
  root.appendChild(svg);

  layout.boxes.forEach((box, i) => {
    const label = document.createElement('div');
    label.className = 'ws';
    label.textContent = windows[i].title;
    label.style.left = `${box.label.x}px`;
    label.style.top = `${box.label.y}px`;
    label.style.maxWidth = `${box.label.maxW}px`;
    root.appendChild(label);
  });

  for (const cell of layout.cells) {
    const w = windows[cell.group];
    root.appendChild(card(w.cards[cell.index], w.workspaceId, cell.x, cell.y));
  }

  if (focusedKey) {
    root.querySelector<HTMLElement>(`[data-key="${CSS.escape(focusedKey)}"]`)?.focus();
  }
  drawAll();
}

function startLoop(): void {
  if (timer !== undefined) window.clearInterval(timer);
  timer = undefined;
  // 웹뷰 문서가 숨어 있으면 돌리지 않는다. 다시 보이면 visibilitychange가 다시 부른다.
  if (document.hidden) return;
  frame = 0;
  drawAll();
  // 움직임을 줄이라는 설정이면 멈춘 한 장만 둔다.
  if (reduceMotion.matches) return;
  timer = window.setInterval(() => {
    frame++;
    drawAll();
  }, FRAME_MS);
}

window.addEventListener('message', (e: MessageEvent<HostMessage>) => {
  if (e.data?.type !== 'board') return;
  windows = e.data.windows;
  render();
});

// 폭이 바뀌어 열 수가 달라질 때만 다시 깐다.
// 폭이 바뀌면 다시 깐다 — 열 수가 같아도 가운데 자리가 달라진다.
new ResizeObserver(() => {
  const w = document.body.clientWidth;
  if (w !== laidWidth) render();
}).observe(document.body);

reduceMotion.addEventListener('change', startLoop);
document.addEventListener('visibilitychange', startLoop);

// 테마가 바뀌면 VS Code가 body의 class와 html의 style(색 변수)을 갈아 끼운다. 그때만 색을 다시 읽는다.
const themeObserver = new MutationObserver(() => {
  colors = undefined;
  if (!document.hidden) drawAll();
});
themeObserver.observe(document.body, { attributes: true, attributeFilter: ['class', 'style'] });
themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ['class', 'style'] });

startLoop();
vscode.postMessage({ type: 'ready' });
