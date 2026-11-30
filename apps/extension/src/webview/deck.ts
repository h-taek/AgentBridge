// 열린 창 덱 웹뷰 (0.10.0). 익스텐션 번들과 따로 out/deckWebview.js(IIFE)로 나가고 deckView가 싣는다.
//
// 호스트가 한 판(창 목록)을 보내면 고정 크기 카드를 뱀 순서로 깔고 워크스페이스마다 박스를 두른다.
// 카드를 누르면 호스트에 어느 카드인지만 알린다 — 어디로 갈지는 호스트가 정한다.

import { layoutDeck, DECK_GEOMETRY, type Rect } from './deckLayout';
import { drawSprite, SPRITE_W, SPRITE_H, type SpriteHarness, type SpriteState, type StatePalette } from './deckSprites';

// 호스트의 DeckWindowView와 같은 모양. 그 모듈은 node 쪽 의존을 끌고 와 여기서 import하지 않는다.
interface CardData {
  sessionId: string;
  name: string;
  model: SpriteHarness;
  activity: 'idle' | 'running' | 'done' | 'unknown' | 'waiting';
  timeAgo: string;
}
interface WindowData {
  workspaceId: string;
  title: string;
  cards: CardData[];
}
type HostMessage = { type: 'deck'; windows: WindowData[] };

declare function acquireVsCodeApi(): { postMessage(msg: unknown): void };

const vscode = acquireVsCodeApi();
const SVG_NS = 'http://www.w3.org/2000/svg';
const SPRITE_SCALE = 2;
const FRAME_MS = 125; // 8fps

const root = document.getElementById('deck') as HTMLDivElement;
const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)');

let windows: WindowData[] = [];
let cols = 0;
let frame = 0;
let timer: number | undefined;
const sprites: Array<{ ctx: CanvasRenderingContext2D; harness: SpriteHarness; state: SpriteState }> = [];

function spriteState(a: CardData['activity']): SpriteState {
  return a === 'unknown' ? 'quiet' : a;
}

function palette(): StatePalette {
  const cs = getComputedStyle(document.documentElement);
  const v = (name: string): string => cs.getPropertyValue(name).trim();
  return { run: v('--deck-run'), wait: v('--deck-wait'), done: v('--deck-done'), quiet: v('--deck-quiet'), idle: v('--deck-idle') };
}

function drawAll(): void {
  const p = palette();
  for (const s of sprites) drawSprite(s.ctx, s.harness, s.state, frame, p);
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
  const g = DECK_GEOMETRY;
  const b = document.createElement('button');
  b.type = 'button';
  b.className = c.activity === 'waiting' ? 'card wait' : 'card';
  b.dataset.key = `${workspaceId}/${c.sessionId}`;
  b.title = c.name;
  b.style.left = `${x}px`;
  b.style.top = `${y}px`;
  b.style.width = `${g.cardW}px`;
  b.style.height = `${g.cardH}px`;
  b.addEventListener('click', () => vscode.postMessage({ type: 'open', workspaceId, sessionId: c.sessionId }));

  const canvas = document.createElement('canvas');
  canvas.width = SPRITE_W;
  canvas.height = SPRITE_H;
  canvas.style.width = `${SPRITE_W * SPRITE_SCALE}px`;
  canvas.style.height = `${SPRITE_H * SPRITE_SCALE}px`;
  canvas.setAttribute('aria-hidden', 'true');
  const ctx = canvas.getContext('2d');
  if (ctx) sprites.push({ ctx, harness: c.model, state: spriteState(c.activity) });

  const name = document.createElement('span');
  name.className = 'name';
  name.textContent = c.name;
  const time = document.createElement('span');
  time.className = 'time';
  time.textContent = c.timeAgo;

  b.append(canvas, name, time);
  return b;
}

function render(): void {
  const focusedKey = (document.activeElement as HTMLElement | null)?.dataset?.key;
  const layout = layoutDeck(
    windows.map((w) => w.cards.length),
    document.body.clientWidth,
  );
  cols = layout.cols;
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
  root.appendChild(svg);

  layout.boxes.forEach((box, i) => {
    const label = document.createElement('div');
    label.className = 'ws';
    label.textContent = windows[i].title;
    label.style.left = `${box.label.x}px`;
    label.style.top = `${box.label.y}px`;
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
  if (e.data?.type !== 'deck') return;
  windows = e.data.windows;
  render();
});

// 폭이 바뀌어 열 수가 달라질 때만 다시 깐다.
new ResizeObserver(() => {
  const next = layoutDeck([], document.body.clientWidth).cols;
  if (next !== cols) render();
}).observe(document.body);

reduceMotion.addEventListener('change', startLoop);

startLoop();
vscode.postMessage({ type: 'ready' });
