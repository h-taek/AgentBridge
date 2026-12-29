// 캐릭터 보드 그리기 (spec/02 2.7절). 익스텐션 웹뷰와 데스크톱 홈이 같은 코드를 쓴다.
//
// 호스트가 한 판(창 목록)을 update로 주면 고정 크기 카드를 뱀 순서로 깔고 워크스페이스마다 박스를 두른다.
// 카드를 누르면 호스트에 어느 카드인지만 알린다 — 어디로 갈지는 호스트가 정한다. 숨기기(끌어 놓기)와
// 이름 고치기도 무엇을 바꿀지만 알리고, 쓰기는 호스트가 한다.
// 모듈을 불러오는 것만으로는 아무것도 하지 않는다. 그리기는 mountBoard를 부를 때 시작한다.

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
} from './boardLayout.ts';
import { drawSprite, type SpriteHarness, type SpriteState, type StatePalette } from './boardSprites.ts';
import { hatFor, type Hat } from './boardHats.ts';

/** 카드 한 장. 호스트가 core의 판에서 옮겨 준다. */
export interface BoardCardData {
  sessionId: string;
  name: string;
  model: SpriteHarness;
  activity: 'idle' | 'running' | 'done' | 'failed' | 'unknown';
  /** 하니스 프로세스가 돌지 않는 세션이다. */
  closed: boolean;
  /** 보드에서 숨긴 카드다. 숨김 묶음으로 옮겨 그린다. */
  hidden: boolean;
  timeAgo: string;
  /** 다른 기기의 세션이면 그 호스트 이름. 시간 옆에 모니터 아이콘을 둔다. */
  host?: string;
}

/** 워크스페이스 묶음 하나. */
export interface BoardWindowData {
  workspaceId: string;
  title: string;
  cards: BoardCardData[];
}

/** 호스트가 update로 주는 판. */
export interface BoardData {
  windows: BoardWindowData[];
  /** 'sidebar' 배치의 카드 크기 프리셋. 'grid' 배치는 쓰지 않는다. */
  cardSize: CardSize;
  /** 숨김 칸의 마우스오버 설명. */
  hideHint: string;
}

type CardRef = { workspaceId: string; sessionId: string };

/** 보드가 호스트에 보내는 것. 카드는 워크스페이스·세션 id로만 가리킨다. */
export type BoardPost =
  | { type: 'ready' }
  | { type: 'open'; workspaceId: string; sessionId: string }
  | { type: 'hide'; cards: CardRef[]; hidden: boolean }
  | { type: 'renameSession'; workspaceId: string; sessionId: string; name: string }
  | { type: 'renameWorkspace'; workspaceId: string; name: string };

/**
 * 판을 까는 방식.
 * - sidebar: 폭이 정한 열 수만큼 깔고 카드 크기는 화면 높이와 cardSize로 정한다. 넘치면 아래로 스크롤한다(익스텐션).
 * - grid: 열 수 × 줄 수를 고정하고 캐릭터 배율도 고정한다. 판 전체를 칸에 맞춰 같은 비율로 키우고 줄이며,
 *   카드가 cols × rows장을 넘으면 아래로 스크롤한다(데스크톱 홈).
 */
export type BoardLayoutOption =
  | { kind: 'sidebar' }
  | {
      kind: 'grid';
      cols: number;
      rows: number;
      scale: number;
      /** 카드 크기를 정하는 기준. 주면 배율을 cols가 아니라 fit.cols 열 판이 fit.width(칸 폭을 받아 기준 폭을 낸다)에
       *  들어가는 크기로 정한다. 칸이 넓어져 열이 늘어도 카드 크기가 그대로다. 없으면 cols 열 판을 칸에 맞춘다. */
      fit?: { cols: number; width: (viewW: number) => number };
    };

export interface BoardMount {
  /** 새 판을 그린다. 이름을 고치거나 카드를 끄는 중이면 끝난 뒤에 그린다. */
  update(data: BoardData): void;
  dispose(): void;
}

const SVG_NS = 'http://www.w3.org/2000/svg';
const FRAME_MS = 125; // 8fps
/** 박스 색 수. 보드 순서대로 돌려 써서 이웃한 박스는 색이 다르다(board.css의 --board-ws-N). */
const BOX_COLORS = 5;
const boxColor = (i: number): string => `var(--board-ws-${i % BOX_COLORS})`;
/** 숨김 묶음의 박스 색. */
const HIDDEN_COLOR = 'var(--board-hidden)';
/** 끄는 중 포인터가 보드 위·아래 끝에서 이 거리(px) 안이면 그쪽으로 스크롤한다. 끝에 가까울수록 빠르다. */
const AUTO_SCROLL_EDGE = 40;
const AUTO_SCROLL_MAX = 16;
// 감은 눈(픽셀). 숨김 칸의 표식이다.
const EYE = ['x...........x', '.x.........x.', '..xxxxxxxxx..', '.x..x...x..x.', 'x...x...x...x'];
const EYE_SCALE = 4;

const keyOf = (workspaceId: string, sessionId: string): string => `${workspaceId}/${sessionId}`;

function spriteState(c: BoardCardData): SpriteState {
  if (c.closed) return 'closed';
  return c.activity === 'unknown' ? 'quiet' : c.activity;
}

/** 한 문서에 보드가 둘 떠도(홈과 새 세션 보드) 박스 마스크 id가 겹치지 않게 한다. */
let maskSeq = 0;

/** 원격 세션 표시: 모니터 아이콘. */
function hostMark(host: string): HTMLSpanElement {
  const mark = document.createElement('span');
  mark.className = 'host';
  mark.title = host;
  mark.innerHTML =
    '<svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><rect x="3" y="4" width="18" height="12.5" rx="2"/><path d="M8.5 20.5h7M12 16.5v4"/></svg>';
  return mark;
}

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

/** grid 배치의 판 크기(배율 1일 때). 카드 cols × rows장이 들어가는 크기다. */
export function gridBase(layout: { cols: number; rows: number; scale: number }): { g: BoardGeometry; width: number; height: number } {
  const g = boardGeometry(layout.scale);
  return {
    g,
    width: 2 * g.padX + layout.cols * g.cardW + (layout.cols - 1) * g.colGap,
    height: g.padTop + layout.rows * (g.cardH + g.rowGap) - g.rowGap + g.padBottom,
  };
}

/** el 안에 보드를 그린다. el은 호스트가 크기를 주는 칸이고, 이 칸이 스크롤한다. */
export function mountBoard(
  el: HTMLElement,
  opts: { post: (msg: BoardPost) => void; layout: BoardLayoutOption },
): BoardMount {
  const { post, layout: layoutOpt } = opts;
  const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)');

  el.classList.add('board-view');
  el.dataset.layout = layoutOpt.kind;
  const sizer = document.createElement('div');
  sizer.className = 'board-sizer';
  const root = document.createElement('div');
  root.className = 'board-canvas';
  sizer.append(root);
  el.append(sizer);

  let disposed = false;
  let windows: BoardWindowData[] = [];
  let cardSize: CardSize = 'medium';
  let hideHint = '';
  /** 마지막으로 깐 칸 크기와 화면 높이. */
  let laidWidth = 0;
  let laidHeight = 0;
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
  /** 진행 중인 끌기를 치우는 함수. 끌기 중에 dispose되면 부른다. */
  let cancelDrag: (() => void) | undefined;
  /** 고른 카드들(워크스페이스/세션 키). Shift+클릭으로 넣고 뺀다. 판이 바뀌어도 남은 카드는 그대로 고른 채다. */
  const selected = new Set<string>();

  function palette(): StatePalette {
    const cs = getComputedStyle(el);
    const v = (name: string): string => cs.getPropertyValue(name).trim();
    return { run: v('--board-run'), wait: v('--board-wait'), done: v('--board-done'), quiet: v('--board-quiet'), idle: v('--board-idle'), fail: v('--board-fail') };
  }

  // 색은 읽어 두고 테마가 바뀔 때만 다시 읽는다. 매 프레임 getComputedStyle을 부르지 않는다.
  function drawAll(): void {
    colors ??= palette();
    const body = document.body.classList;
    const light = body.contains('vscode-light') || body.contains('vscode-high-contrast-light');
    for (const s of sprites) drawSprite(s.ctx, s.harness, s.state, frame, colors, s.hat, light);
  }

  function finishBusy(): void {
    busy = false;
    if (pending) {
      pending = false;
      render();
    }
  }

  /**
   * 글자를 누르면 그 자리에서 입력칸으로 바뀐다(spec/02 2.7절). Enter와 입력칸 밖 누르기는 저장, Esc는 취소다.
   * 빈 이름은 저장하지 않는다.
   */
  function editInPlace(target: HTMLElement, current: () => string, save: (v: string) => void): void {
    target.addEventListener('click', (e) => {
      e.stopPropagation();
      if (suppressClick || target.querySelector('input')) return;
      busy = true;
      const input = document.createElement('input');
      input.className = 'rename';
      input.value = current();
      input.spellcheck = false;
      target.replaceChildren(input);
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
  function currentCard(workspaceId: string, sessionId: string): BoardCardData | undefined {
    return windows.find((w) => w.workspaceId === workspaceId)?.cards.find((c) => c.sessionId === sessionId);
  }

  function clearSelection(): void {
    if (selected.size === 0) return;
    selected.clear();
    for (const c of root.querySelectorAll('.card.selected')) c.classList.remove('selected');
  }

  /** 여러 카드를 한 번에 숨기거나 꺼낸다. 판이 다시 오기 전에 먼저 옮겨 그리고, 호스트는 쓰고 나서 새 판을 보낸다. */
  function setHidden(cards: CardRef[], hidden: boolean): void {
    if (cards.length === 0) return;
    for (const { workspaceId, sessionId } of cards) {
      const c = currentCard(workspaceId, sessionId);
      if (c) c.hidden = hidden;
    }
    post({ type: 'hide', cards: cards.map(({ workspaceId, sessionId }) => ({ workspaceId, sessionId })), hidden });
  }

  /** 판을 키우고 줄인 비율. sidebar 배치는 늘 1이다. */
  let zoom = 1;

  /**
   * 카드를 포인터로 끈다(spec/02 2.7절). HTML5 끌어 놓기는 VS Code가 웹뷰 위에서 가로챌 수 있어 쓰지 않는다.
   * 4px 넘게 움직여야 끌기가 시작된다. 고른 카드를 끌면 고른 카드가 모두 함께 옮겨지고, 고르지 않은 카드를
   * 끌면 그 한 장만이다. 숨김 칸에 놓으면 숨고, 숨긴 카드를 숨김 묶음 밖에 놓으면 다시 나온다.
   */
  function draggable(card: HTMLElement, workspaceId: string, c: BoardCardData): void {
    card.addEventListener('pointerdown', (e) => {
      if (e.button !== 0 || busy || e.shiftKey) return;
      const sx = e.clientX;
      const sy = e.clientY;
      let px = sx;
      let py = sy;
      let ghost: HTMLElement | undefined;
      let scroller: number | undefined;
      let dx = 0;
      let dy = 0;
      /** 복사본이 놓인 자리와 쓴 left·top 사이의 어긋남(조상의 transform·filter 등으로 fixed 기준이 달라지는 경우). */
      let ox = 0;
      let oy = 0;
      const own = keyOf(workspaceId, c.sessionId);
      // 함께 옮길 카드 — 끈 카드가 고른 카드면 고른 카드 모두, 아니면 그 한 장.
      // 지금 판에서 고른다. 키는 잘라 읽지 않는다 — 원격 워크스페이스 id에는 '/'가 있다.
      const group = (): Array<CardRef & { hidden: boolean }> => {
        const keys = selected.has(own) ? selected : new Set([own]);
        return windows.flatMap(({ workspaceId: w, cards }) =>
          cards
            .filter((x) => keys.has(keyOf(w, x.sessionId)))
            .map((x) => ({ workspaceId: w, sessionId: x.sessionId, hidden: x.hidden })),
        );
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
        const box = el.getBoundingClientRect();
        const top = Math.max(0, box.top);
        const bottom = Math.min(window.innerHeight, box.bottom);
        const step =
          py > bottom - AUTO_SCROLL_EDGE
            ? Math.ceil(((py - (bottom - AUTO_SCROLL_EDGE)) / AUTO_SCROLL_EDGE) * AUTO_SCROLL_MAX)
            : py < top + AUTO_SCROLL_EDGE
              ? -Math.ceil(((top + AUTO_SCROLL_EDGE - py) / AUTO_SCROLL_EDGE) * AUTO_SCROLL_MAX)
              : 0;
        if (step !== 0) {
          el.scrollBy(0, step);
          markOver();
        }
        scroller = window.requestAnimationFrame(autoScroll);
      };
      const place = (): void => {
        if (!ghost) return;
        ghost.style.left = `${px - dx - ox}px`;
        ghost.style.top = `${py - dy - oy}px`;
      };
      const move = (ev: PointerEvent): void => {
        px = ev.clientX;
        py = ev.clientY;
        if (!ghost) {
          if (Math.hypot(px - sx, py - sy) < 4) return;
          busy = true;
          const r = card.getBoundingClientRect();
          dx = sx - r.left;
          dy = sy - r.top;
          ghost = card.cloneNode(true) as HTMLElement;
          ghost.classList.add('ghost');
          ghost.classList.remove('selected');
          const from = card.querySelector('canvas');
          const to = ghost.querySelector('canvas');
          if (from && to) to.getContext('2d')?.drawImage(from, 0, 0);
          // 판을 키우고 줄였으면 복사본도 같은 비율로 보인다.
          if (zoom !== 1) {
            ghost.style.transformOrigin = '0 0';
            ghost.style.transform = `scale(${zoom})`;
          }
          // 여러 장을 옮기면 몇 장인지 숫자로 붙인다.
          const n = group().length;
          if (n > 1) {
            const badge = document.createElement('span');
            badge.className = 'count';
            badge.textContent = String(n);
            ghost.appendChild(badge);
          }
          el.appendChild(ghost);
          // fixed의 기준이 화면이 아닌 조상이면(transform·filter가 걸린 조상) 쓴 자리와 실제 자리가 어긋난다. 한 번 재서 맞춘다.
          ghost.style.left = '0px';
          ghost.style.top = '0px';
          const at = ghost.getBoundingClientRect();
          ox = at.left;
          oy = at.top;
          for (const k of selected.has(own) ? selected : [own]) {
            root.querySelector(`[data-key="${CSS.escape(k)}"]`)?.classList.add('lifted');
          }
          el.classList.add('dragging');
          scroller = window.requestAnimationFrame(autoScroll);
        }
        place();
        markOver();
      };
      const stop = (): void => {
        window.removeEventListener('pointermove', move);
        window.removeEventListener('pointerup', up);
        window.removeEventListener('pointercancel', up);
        if (scroller !== undefined) window.cancelAnimationFrame(scroller);
        scroller = undefined;
        ghost?.remove();
        el.classList.remove('dragging');
        cancelDrag = undefined;
      };
      const up = (ev: PointerEvent): void => {
        const dragged = ghost !== undefined;
        const hit = dragged ? hitAt(ev.clientX, ev.clientY) : null;
        stop();
        if (!dragged) return;
        suppressClick = true;
        window.setTimeout(() => {
          suppressClick = false;
        }, 0);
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
      cancelDrag = stop;
      window.addEventListener('pointermove', move);
      window.addEventListener('pointerup', up);
      window.addEventListener('pointercancel', up);
    });
  }

  function card(c: BoardCardData, workspaceId: string, color: string, x: number, y: number, g: BoardGeometry, scale: number): HTMLDivElement {
    const b = document.createElement('div');
    b.tabIndex = 0;
    b.setAttribute('role', 'button');
    b.dataset.probe = 'home.card';
    const key = keyOf(workspaceId, c.sessionId);
    b.className = ['card', c.closed ? 'closed' : '', c.hidden ? 'hidden' : '', selected.has(key) ? 'selected' : '']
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
    const open = (): void => post({ type: 'open', workspaceId, sessionId: c.sessionId });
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
        post({ type: 'renameSession', workspaceId, sessionId: c.sessionId, name: v });
      },
    );
    // 경과 시간은 왼쪽 위 구석에 겹쳐 놓는다.
    const time = document.createElement('span');
    time.className = 'time';
    time.textContent = c.timeAgo;
    time.style.fontSize = `${k.timeSize}px`;
    time.style.left = `${k.border + k.pad + 1}px`;
    time.style.top = `${k.border + k.pad + 1}px`;

    if (c.host) time.append(hostMark(c.host));
    b.append(canvas, name, time);
    return b;
  }

  function zone(x: number, y: number, g: BoardGeometry, count: number): HTMLDivElement {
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
    num.className = 'count';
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
    if (disposed) return;
    if (busy) {
      pending = true;
      return;
    }
    const viewW = el.clientWidth;
    const viewH = el.clientHeight;
    // 칸이 가려져 크기가 0이면 그리지 않는다. 다시 보여 크기가 잡히면 ResizeObserver가 부른다.
    if (layoutOpt.kind === 'grid' && (viewW === 0 || viewH === 0)) return;
    const focusedKey = (document.activeElement as HTMLElement | null)?.dataset?.key;
    laidWidth = viewW;
    laidHeight = viewH;
    // sidebar: 카드 크기는 창이 떠 있는 모니터의 화면 높이와 프리셋으로 정한다. 보드 폭과는 상관없다.
    // grid: 배율은 고정이고 판 전체를 칸에 맞춰 키우고 줄인다.
    laidScreen = window.screen.height;
    let scale: number;
    let g: BoardGeometry;
    let boardW: number;
    if (layoutOpt.kind === 'grid') {
      const base = gridBase(layoutOpt);
      scale = layoutOpt.scale;
      g = base.g;
      boardW = base.width;
      const fit = layoutOpt.fit;
      const byWidth = fit ? fit.width(viewW) / gridBase({ ...layoutOpt, cols: fit.cols }).width : viewW / base.width;
      // 기준 폭으로 정한 배율이어도 실제 칸을 넘지는 않는다.
      zoom = Math.min(byWidth, viewW / base.width, viewH / base.height);
    } else {
      scale = spriteScaleFor(laidScreen, cardSize);
      g = boardGeometry(scale);
      boardW = viewW;
      zoom = 1;
    }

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
    const layout = layoutBoard(counts, boardW, g);
    sprites.length = 0;
    root.replaceChildren();
    root.style.width = `${layout.width}px`;
    root.style.height = `${layout.height}px`;
    // 스크롤 길이는 줄이고 키운 크기를 따라간다. 가운데에 놓는다.
    sizer.style.width = `${layout.width * zoom}px`;
    sizer.style.height = `${layout.height * zoom}px`;
    sizer.style.marginLeft = zoom === 1 ? '' : `${Math.max(0, (viewW - layout.width * zoom) / 2)}px`;
    root.style.transform = zoom === 1 ? '' : `scale(${zoom})`;

    const svg = document.createElementNS(SVG_NS, 'svg');
    svg.setAttribute('width', String(layout.width));
    svg.setAttribute('height', String(layout.height));
    svg.setAttribute('shape-rendering', 'crispEdges');
    svg.setAttribute('aria-hidden', 'true');
    // 숨김 칸은 박스를 두르지 않는다. 펼친 숨긴 카드는 회색 박스로 묶는다.
    const boxes = layout.boxes
      .map((box, i) => ({ box, color: i === hiddenGroup ? HIDDEN_COLOR : boxColor(i), i }))
      .filter(({ i }) => i !== zoneGroup);
    // 박스는 테두리만 그린다. 바깥 면에서 안쪽 면과 모서리 홈을 마스크로 도려내고 계단 칸을 되살린다. 안을 바탕색으로
    // 덮지 않으므로 보드 바탕이 비치는 호스트(데스크톱 창 투명 효과)에서도 박스 안이 바탕과 같다.
    const defs = document.createElementNS(SVG_NS, 'defs');
    svg.appendChild(defs);
    boxes.forEach(({ box, color }) => {
      const mask = document.createElementNS(SVG_NS, 'mask');
      const id = `board-box-${++maskSeq}`;
      mask.setAttribute('id', id);
      mask.setAttribute('maskUnits', 'userSpaceOnUse');
      const cut = (rects: Rect[], fill: string) =>
        rects.forEach((a) => {
          const r = rect(a, '', color);
          r.setAttribute('fill', fill);
          mask.appendChild(r);
        });
      cut(box.outer, 'white');
      cut(box.inner, 'black');
      cut(box.notch, 'black');
      cut(box.step, 'white');
      defs.appendChild(mask);
      const g = document.createElementNS(SVG_NS, 'g');
      g.setAttribute('mask', `url(#${id})`);
      [...box.outer, ...box.step].forEach((a) => g.appendChild(rect(a, 'edge', color)));
      svg.appendChild(g);
    });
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
          post({ type: 'renameWorkspace', workspaceId: w.workspaceId, name: v });
        },
      );
      label.append(text);
      root.appendChild(label);
    });

    for (const cell of layout.cells) {
      if (cell.group === zoneGroup) {
        root.appendChild(zone(cell.x, cell.y, g, hidden.length));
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
    // 문서가 숨어 있으면 돌리지 않는다. 다시 보이면 visibilitychange가 다시 부른다.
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

  // 칸 크기가 바뀌면 다시 깐다. sidebar는 폭만 본다 — 열 수가 같아도 가운데 자리가 달라진다. grid는 판 전체의
  // 비율이 폭과 높이 둘 다에 걸린다.
  const resizeObserver = new ResizeObserver(() => {
    if (el.clientWidth !== laidWidth || (layoutOpt.kind === 'grid' && el.clientHeight !== laidHeight)) render();
  });
  resizeObserver.observe(el);

  // 창을 다른 모니터로 옮기면 화면 높이가 바뀐다. 창 이동은 알려 주는 이벤트가 없어 1초마다 본다. grid는 화면 높이를 쓰지 않는다.
  const screenTimer =
    layoutOpt.kind === 'sidebar'
      ? window.setInterval(() => {
          if (!document.hidden && window.screen.height !== laidScreen) render();
        }, 1000)
      : undefined;

  // Esc나 보드 빈 곳 누르기는 고른 것을 푼다.
  const onKeydown = (e: KeyboardEvent): void => {
    if (e.key === 'Escape' && !busy) clearSelection();
  };
  const onClick = (e: MouseEvent): void => {
    if (!(e.target as HTMLElement).closest('.card, .zone, .ws')) clearSelection();
  };
  window.addEventListener('keydown', onKeydown);
  document.addEventListener('click', onClick);
  reduceMotion.addEventListener('change', startLoop);
  document.addEventListener('visibilitychange', startLoop);

  // 테마가 바뀌면 호스트가 body의 class와 html의 style(색 변수)을 갈아 끼운다. 그때만 색을 다시 읽는다.
  const themeObserver = new MutationObserver(() => {
    colors = undefined;
    if (!document.hidden) render();
  });
  themeObserver.observe(document.body, { attributes: true, attributeFilter: ['class', 'style'] });
  themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ['class', 'style'] });

  startLoop();
  post({ type: 'ready' });

  return {
    update(data) {
      windows = data.windows;
      cardSize = data.cardSize;
      hideHint = data.hideHint;
      render();
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      cancelDrag?.();
      if (timer !== undefined) window.clearInterval(timer);
      if (screenTimer !== undefined) window.clearInterval(screenTimer);
      resizeObserver.disconnect();
      themeObserver.disconnect();
      window.removeEventListener('keydown', onKeydown);
      document.removeEventListener('click', onClick);
      reduceMotion.removeEventListener('change', startLoop);
      document.removeEventListener('visibilitychange', startLoop);
      sprites.length = 0;
      sizer.remove();
      el.classList.remove('board-view', 'dragging');
      delete el.dataset.layout;
    },
  };
}
