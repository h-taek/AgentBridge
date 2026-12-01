// 열린 창 보드 웹뷰 (0.10.0). 익스텐션 번들과 따로 out/boardWebview.js(IIFE)로 나가고 boardView가 싣는다.
//
// 호스트가 한 판(창 목록)을 보내면 고정 크기 카드를 뱀 순서로 깔고 워크스페이스마다 박스를 두른다.
// 카드를 누르면 호스트에 어느 카드인지만 알린다 — 어디로 갈지는 호스트가 정한다. 숨기기(끌어 놓기)와
// 이름 고치기도 무엇을 바꿀지만 알리고, 쓰기는 호스트가 한다.

import {
  layoutBoard,
  boardGeometry,
  spriteScaleFor,
  CARD_CONTENT,
  SPRITE_W,
  SPRITE_H,
  type BoardGeometry,
  type CardSize,
  type Rect,
} from './boardLayout';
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
  /** 보드에서 숨긴 카드다. 숨김 묶음으로 옮겨 그린다. */
  hidden: boolean;
  timeAgo: string;
}
interface WindowData {
  workspaceId: string;
  title: string;
  cards: CardData[];
}
type HostMessage = { type: 'board'; windows: WindowData[]; cardSize: CardSize; hideHint: string };

declare function acquireVsCodeApi(): { postMessage(msg: unknown): void };

const vscode = acquireVsCodeApi();
const SVG_NS = 'http://www.w3.org/2000/svg';
const FRAME_MS = 125; // 8fps

const root = document.getElementById('board') as HTMLDivElement;
const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)');

let windows: WindowData[] = [];
let cardSize: CardSize = 'medium';
let hideHint = '';
/** 마지막으로 깐 폭과 화면 높이. */
let laidWidth = 0;
let laidScreen = 0;
let frame = 0;
let timer: number | undefined;
let colors: StatePalette | undefined;
const sprites: Array<{ ctx: CanvasRenderingContext2D; harness: SpriteHarness; state: SpriteState; hat: Hat }> = [];
/** 숨김 칸을 눌러 숨긴 카드를 펼쳤다. */
let expanded = false;
/**
 * 이름을 고치거나 카드를 끄는 중이다. 그동안 온 판은 받아만 두고 끝난 뒤에 그린다 — 다시 그리면
 * 입력칸과 끄는 카드가 사라진다.
 */
let busy = false;
let pending = false;
/** 끌기가 끝난 직후의 click은 버린다. */
let suppressClick = false;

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

/** 박스 색 수. 보드 순서대로 돌려 써서 이웃한 박스는 색이 다르다(boardView의 --board-ws-N). */
const BOX_COLORS = 5;
const boxColor = (i: number): string => `var(--board-ws-${i % BOX_COLORS})`;
/** 숨김 묶음의 박스 색. */
const HIDDEN_COLOR = 'var(--board-hidden)';

function rect(a: Rect, cls: string, color: string): SVGRectElement {
  const r = document.createElementNS(SVG_NS, 'rect');
  r.setAttribute('x', String(a[0]));
  r.setAttribute('y', String(a[1]));
  r.setAttribute('width', String(a[2]));
  r.setAttribute('height', String(a[3]));
  r.setAttribute('class', cls);
  r.style.setProperty('--ws', color);
  return r;
}

function finishBusy(): void {
  busy = false;
  if (pending) {
    pending = false;
    render();
  }
}

/**
 * 글자를 누르면 그 자리에서 입력칸으로 바뀐다(spec/05 §8). Enter와 입력칸 밖 누르기는 저장, Esc는 취소다.
 * 빈 이름은 저장하지 않는다.
 */
function editInPlace(el: HTMLElement, current: () => string, save: (v: string) => void): void {
  el.addEventListener('click', (e) => {
    e.stopPropagation();
    if (suppressClick || el.querySelector('input')) return;
    busy = true;
    const input = document.createElement('input');
    input.className = 'rename';
    input.value = current();
    input.spellcheck = false;
    el.replaceChildren(input);
    input.focus();
    input.select();
    let done = false;
    const finish = (keep: boolean): void => {
      if (done) return;
      done = true;
      const v = input.value.trim();
      if (keep && v && v !== current()) save(v);
      pending = true;
      finishBusy();
    };
    input.addEventListener('keydown', (ev) => {
      ev.stopPropagation();
      if (ev.key === 'Enter') finish(true);
      else if (ev.key === 'Escape') finish(false);
    });
    input.addEventListener('blur', () => finish(true));
    input.addEventListener('click', (ev) => ev.stopPropagation());
    input.addEventListener('pointerdown', (ev) => ev.stopPropagation());
  });
}

/**
 * 지금 들고 있는 판에서 그 카드를 찾는다. 끄거나 고치는 동안 새 판이 왔으면 그린 때의 카드는 옛 판의
 * 것이라, 바뀐 값은 새 판의 카드에 적어야 다시 그릴 때 남는다.
 */
function currentCard(workspaceId: string, sessionId: string): CardData | undefined {
  return windows.find((w) => w.workspaceId === workspaceId)?.cards.find((c) => c.sessionId === sessionId);
}

/** 고른 카드들(워크스페이스/세션 키). Shift+클릭으로 넣고 뺀다. 판이 바뀌어도 남은 카드는 그대로 고른 채다. */
const selected = new Set<string>();
const keyOf = (workspaceId: string, sessionId: string): string => `${workspaceId}/${sessionId}`;

function clearSelection(): void {
  if (selected.size === 0) return;
  selected.clear();
  for (const el of root.querySelectorAll('.card.selected')) el.classList.remove('selected');
}

/** 여러 카드를 한 번에 숨기거나 꺼낸다. 판이 다시 오기 전에 먼저 옮겨 그리고, 호스트는 쓰고 나서 새 판을 보낸다. */
function setHidden(cards: Array<{ workspaceId: string; sessionId: string }>, hidden: boolean): void {
  if (cards.length === 0) return;
  for (const { workspaceId, sessionId } of cards) {
    const c = currentCard(workspaceId, sessionId);
    if (c) c.hidden = hidden;
  }
  vscode.postMessage({ type: 'hide', cards: cards.map(({ workspaceId, sessionId }) => ({ workspaceId, sessionId })), hidden });
}

/** 끄는 중 포인터가 보드 위·아래 끝에서 이 거리(px) 안이면 그쪽으로 스크롤한다. 끝에 가까울수록 빠르다. */
const AUTO_SCROLL_EDGE = 40;
const AUTO_SCROLL_MAX = 16;

/**
 * 카드를 포인터로 끈다(spec/05 §7). HTML5 끌어 놓기는 VS Code가 웹뷰 위에서 가로챌 수 있어 쓰지 않는다.
 * 4px 넘게 움직여야 끌기가 시작된다. 고른 카드를 끌면 고른 카드가 모두 함께 옮겨지고, 고르지 않은 카드를
 * 끌면 그 한 장만이다. 숨김 칸에 놓으면 숨고, 숨긴 카드를 숨김 묶음 밖에 놓으면 다시 나온다.
 */
function draggable(el: HTMLElement, workspaceId: string, c: CardData): void {
  el.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || busy || e.shiftKey) return;
    const sx = e.clientX;
    const sy = e.clientY;
    let px = sx;
    let py = sy;
    let ghost: HTMLElement | undefined;
    let scroller: number | undefined;
    let dx = 0;
    let dy = 0;
    const own = keyOf(workspaceId, c.sessionId);
    // 함께 옮길 카드 — 끈 카드가 고른 카드면 고른 카드 모두, 아니면 그 한 장.
    const group = (): Array<{ workspaceId: string; sessionId: string; hidden: boolean }> => {
      const keys = selected.has(own) ? [...selected] : [own];
      return keys.flatMap((k) => {
        const [w, sid] = k.split('/');
        const now = currentCard(w, sid);
        return now ? [{ workspaceId: w, sessionId: sid, hidden: now.hidden }] : [];
      });
    };
    const hitAt = (x: number, y: number): Element | null => {
      if (ghost) ghost.style.display = 'none';
      const hit = document.elementFromPoint(x, y);
      if (ghost) ghost.style.display = '';
      return hit;
    };
    const markOver = (): void => {
      root.querySelector('.zone')?.classList.toggle('over', !!hitAt(px, py)?.closest('.zone'));
    };
    // 포인터가 위·아래 끝 가까이 머물러 있어도 계속 스크롤되게 프레임마다 본다.
    const autoScroll = (): void => {
      const h = window.innerHeight;
      const step =
        py > h - AUTO_SCROLL_EDGE
          ? Math.ceil(((py - (h - AUTO_SCROLL_EDGE)) / AUTO_SCROLL_EDGE) * AUTO_SCROLL_MAX)
          : py < AUTO_SCROLL_EDGE
            ? -Math.ceil(((AUTO_SCROLL_EDGE - py) / AUTO_SCROLL_EDGE) * AUTO_SCROLL_MAX)
            : 0;
      if (step !== 0) {
        window.scrollBy(0, step);
        markOver();
      }
      scroller = window.requestAnimationFrame(autoScroll);
    };
    const move = (ev: PointerEvent): void => {
      px = ev.clientX;
      py = ev.clientY;
      if (!ghost) {
        if (Math.hypot(px - sx, py - sy) < 4) return;
        busy = true;
        const r = el.getBoundingClientRect();
        dx = sx - r.left;
        dy = sy - r.top;
        ghost = el.cloneNode(true) as HTMLElement;
        ghost.classList.add('ghost');
        ghost.classList.remove('selected');
        const from = el.querySelector('canvas');
        const to = ghost.querySelector('canvas');
        if (from && to) to.getContext('2d')?.drawImage(from, 0, 0);
        // 여러 장을 옮기면 몇 장인지 숫자로 붙인다.
        const n = group().length;
        if (n > 1) {
          const badge = document.createElement('span');
          badge.className = 'count';
          badge.textContent = String(n);
          ghost.appendChild(badge);
        }
        document.body.appendChild(ghost);
        for (const k of selected.has(own) ? selected : [own]) {
          root.querySelector(`[data-key="${CSS.escape(k)}"]`)?.classList.add('lifted');
        }
        document.body.classList.add('dragging');
        scroller = window.requestAnimationFrame(autoScroll);
      }
      ghost.style.left = `${px - dx}px`;
      ghost.style.top = `${py - dy}px`;
      markOver();
    };
    const up = (ev: PointerEvent): void => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', up);
      if (!ghost) return;
      if (scroller !== undefined) window.cancelAnimationFrame(scroller);
      suppressClick = true;
      window.setTimeout(() => {
        suppressClick = false;
      }, 0);
      const hit = hitAt(ev.clientX, ev.clientY);
      ghost.remove();
      document.body.classList.remove('dragging');
      const cards = group();
      if (hit?.closest('.zone')) {
        setHidden(cards.filter((x) => !x.hidden), true);
        clearSelection();
      } else if (c.hidden && !hit?.closest('.card.hidden')) {
        setHidden(cards.filter((x) => x.hidden), false);
        clearSelection();
      }
      pending = true;
      finishBusy();
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', up);
  });
}

function card(c: CardData, workspaceId: string, color: string, x: number, y: number, g: BoardGeometry, scale: number): HTMLDivElement {
  const b = document.createElement('div');
  b.tabIndex = 0;
  b.setAttribute('role', 'button');
  const key = keyOf(workspaceId, c.sessionId);
  b.className = [
    'card',
    c.closed ? 'closed' : c.activity === 'waiting' ? 'wait' : '',
    c.hidden ? 'hidden' : '',
    selected.has(key) ? 'selected' : '',
  ]
    .filter(Boolean)
    .join(' ');
  b.dataset.key = key;
  b.style.setProperty('--ws', color);
  b.title = c.name;
  b.style.left = `${x}px`;
  b.style.top = `${y}px`;
  b.style.width = `${g.cardW}px`;
  b.style.height = `${g.cardH}px`;
  const k = CARD_CONTENT;
  // 테두리는 CSS가 계단 모서리로 그린다(바깥 면 = 테두리 색, ::before = 안쪽 면). 여백은 테두리 안쪽부터다.
  b.style.padding = `${k.border + k.pad}px`;
  const open = (): void => vscode.postMessage({ type: 'open', workspaceId, sessionId: c.sessionId });
  b.addEventListener('click', (e) => {
    if (suppressClick) return;
    // Shift+클릭은 고르기만 한다 — 고른 카드에 넣고, 이미 골랐으면 뺀다.
    if (e.shiftKey) {
      if (selected.has(key)) selected.delete(key);
      else selected.add(key);
      b.classList.toggle('selected', selected.has(key));
      return;
    }
    clearSelection();
    open();
  });
  b.addEventListener('keydown', (e) => {
    if (e.target !== b || (e.key !== 'Enter' && e.key !== ' ')) return;
    e.preventDefault();
    open();
  });
  draggable(b, workspaceId, c);

  const canvas = document.createElement('canvas');
  canvas.width = SPRITE_W;
  canvas.height = SPRITE_H;
  canvas.style.width = `${SPRITE_W * scale}px`;
  canvas.style.height = `${SPRITE_H * scale}px`;
  canvas.setAttribute('aria-hidden', 'true');
  const ctx = canvas.getContext('2d');
  if (ctx) sprites.push({ ctx, harness: c.model, state: spriteState(c), hat: hatFor(c.sessionId) });

  const name = document.createElement('span');
  name.className = 'name';
  name.textContent = c.name;
  name.style.fontSize = `${k.nameSize}px`;
  name.style.lineHeight = `${k.nameLine}px`;
  editInPlace(
    name,
    () => c.name,
    (v) => {
      const now = currentCard(workspaceId, c.sessionId);
      if (now) now.name = v;
      vscode.postMessage({ type: 'renameSession', workspaceId, sessionId: c.sessionId, name: v });
    },
  );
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

// 감은 눈(픽셀). 숨김 칸의 표식이다.
const EYE = ['x...........x', '.x.........x.', '..xxxxxxxxx..', '.x..x...x..x.', 'x...x...x...x'];
const EYE_SCALE = 4;

function zone(x: number, y: number, g: BoardGeometry, count: number, waiting: boolean): HTMLDivElement {
  const z = document.createElement('div');
  z.className = ['zone', count === 0 ? 'empty' : '', expanded ? 'open' : ''].filter(Boolean).join(' ');
  z.style.left = `${x}px`;
  z.style.top = `${y}px`;
  z.style.width = `${g.cardW}px`;
  z.style.height = `${g.cardH}px`;
  z.title = hideHint;
  const cv = document.createElement('canvas');
  cv.width = EYE[0].length;
  cv.height = EYE.length;
  cv.style.width = `${EYE[0].length * EYE_SCALE}px`;
  cv.style.height = `${EYE.length * EYE_SCALE}px`;
  cv.setAttribute('aria-hidden', 'true');
  const ctx = cv.getContext('2d');
  if (ctx) {
    ctx.fillStyle = (colors ??= palette()).idle;
    EYE.forEach((row, yy) => [...row].forEach((ch, xx) => ch === 'x' && ctx.fillRect(xx, yy, 1, 1)));
  }
  const num = document.createElement('span');
  num.className = waiting ? 'count wait' : 'count';
  num.textContent = count > 0 ? String(count) : '';
  z.append(cv, num);
  z.addEventListener('click', () => {
    if (count === 0 || suppressClick) return;
    expanded = !expanded;
    render();
  });
  return z;
}

function render(): void {
  if (busy) {
    pending = true;
    return;
  }
  const focusedKey = (document.activeElement as HTMLElement | null)?.dataset?.key;
  laidWidth = document.body.clientWidth;
  // 카드 크기는 창이 떠 있는 모니터의 화면 높이와 프리셋으로 정한다. 보드 폭과는 상관없다.
  laidScreen = window.screen.height;
  const scale = spriteScaleFor(laidScreen, cardSize);
  const g = boardGeometry(scale);

  // 숨긴 카드는 숨김 묶음으로 옮긴다. 박스 색은 남은 워크스페이스의 순서로 돌린다.
  const shown = windows
    .map((w) => ({ ...w, cards: w.cards.filter((c) => !c.hidden) }))
    .filter((w) => w.cards.length > 0);
  const hidden = windows.flatMap((w) => w.cards.filter((c) => c.hidden).map((c) => ({ c, workspaceId: w.workspaceId })));
  // 판에서 사라진 카드는 고른 것에서도 뺀다.
  const present = new Set(windows.flatMap((w) => w.cards.map((c) => keyOf(w.workspaceId, c.sessionId))));
  for (const k of selected) if (!present.has(k)) selected.delete(k);
  if (hidden.length === 0) expanded = false;
  // 숨김 칸은 뱀 순서의 맨 끝 한 칸이다. 숨긴 카드가 없어도 늘 보인다 — 숨기기가 있다는 것을 알린다.
  // 숨김 칸은 혼자 한 묶음이고, 펼친 숨긴 카드는 그 뒤의 묶음이다. 한 묶음으로 두면 묶음 안을 왼쪽
  // 위부터 채우는 규칙 때문에 펼칠 때 숨김 칸 자리가 바뀐다.
  const zoneGroup = shown.length;
  const hiddenGroup = expanded ? zoneGroup + 1 : -1;
  const counts = [...shown.map((w) => w.cards.length), 1, ...(expanded ? [hidden.length] : [])];
  const layout = layoutBoard(counts, laidWidth, g);
  sprites.length = 0;
  root.replaceChildren();
  root.style.width = `${layout.width}px`;
  root.style.height = `${layout.height}px`;

  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('width', String(layout.width));
  svg.setAttribute('height', String(layout.height));
  svg.setAttribute('shape-rendering', 'crispEdges');
  svg.setAttribute('aria-hidden', 'true');
  // 숨김 칸은 박스를 두르지 않는다. 펼친 숨긴 카드는 회색 박스로 묶는다.
  const boxes = layout.boxes
    .map((box, i) => ({ box, color: i === hiddenGroup ? HIDDEN_COLOR : boxColor(i), i }))
    .filter(({ i }) => i !== zoneGroup);
  boxes.forEach(({ box, color }) => box.outer.forEach((a) => svg.appendChild(rect(a, 'edge', color))));
  boxes.forEach(({ box, color }) => box.inner.forEach((a) => svg.appendChild(rect(a, 'fill', color))));
  boxes.forEach(({ box, color }) => box.notch.forEach((a) => svg.appendChild(rect(a, 'clear', color))));
  boxes.forEach(({ box, color }) => box.step.forEach((a) => svg.appendChild(rect(a, 'edge', color))));
  root.appendChild(svg);

  // 이름표 — 박스 위 선에 붙어 아래로 내려오는 꼬리표. 글자를 누르면 워크스페이스 이름을 고친다.
  shown.forEach((w, i) => {
    const box = layout.boxes[i];
    const label = document.createElement('div');
    label.className = 'ws';
    label.style.setProperty('--ws', boxColor(i));
    label.style.left = `${box.label.x}px`;
    label.style.top = `${box.label.y}px`;
    label.style.maxWidth = `${box.label.maxW}px`;
    const text = document.createElement('span');
    text.textContent = w.title;
    editInPlace(
      text,
      () => windows.find((x) => x.workspaceId === w.workspaceId)?.title ?? w.title,
      (v) => {
        const now = windows.find((x) => x.workspaceId === w.workspaceId);
        if (now) now.title = v;
        vscode.postMessage({ type: 'renameWorkspace', workspaceId: w.workspaceId, name: v });
      },
    );
    label.append(text);
    root.appendChild(label);
  });

  const waitingHidden = hidden.some(({ c }) => !c.closed && c.activity === 'waiting');
  for (const cell of layout.cells) {
    if (cell.group === zoneGroup) {
      root.appendChild(zone(cell.x, cell.y, g, hidden.length, waitingHidden));
      continue;
    }
    if (cell.group === hiddenGroup) {
      const h = hidden[cell.index];
      root.appendChild(card(h.c, h.workspaceId, HIDDEN_COLOR, cell.x, cell.y, g, scale));
      continue;
    }
    const w = shown[cell.group];
    root.appendChild(card(w.cards[cell.index], w.workspaceId, boxColor(cell.group), cell.x, cell.y, g, scale));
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
  cardSize = e.data.cardSize;
  hideHint = e.data.hideHint;
  render();
});

// 폭이 바뀌면 다시 깐다 — 열 수가 같아도 가운데 자리가 달라진다.
new ResizeObserver(() => {
  const w = document.body.clientWidth;
  if (w !== laidWidth) render();
}).observe(document.body);

// 창을 다른 모니터로 옮기면 화면 높이가 바뀐다. 창 이동은 알려 주는 이벤트가 없어 1초마다 본다.
window.setInterval(() => {
  if (!document.hidden && window.screen.height !== laidScreen) render();
}, 1000);

// Esc나 보드 빈 곳 누르기는 고른 것을 푼다.
window.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && !busy) clearSelection();
});
document.addEventListener('click', (e) => {
  if (!(e.target as HTMLElement).closest('.card, .zone, .ws')) clearSelection();
});

reduceMotion.addEventListener('change', startLoop);
document.addEventListener('visibilitychange', startLoop);

// 테마가 바뀌면 VS Code가 body의 class와 html의 style(색 변수)을 갈아 끼운다. 그때만 색을 다시 읽는다.
const themeObserver = new MutationObserver(() => {
  colors = undefined;
  if (!document.hidden) render();
});
themeObserver.observe(document.body, { attributes: true, attributeFilter: ['class', 'style'] });
themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ['class', 'style'] });

startLoop();
vscode.postMessage({ type: 'ready' });
