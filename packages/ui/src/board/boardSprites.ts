// 열린 창 보드의 하니스 캐릭터 (0.10.0). docs/spec/02_requirements.md 2.7절의 캐릭터 정의를
// 옮겼다 — claude Clawd(감은 눈 2칸), codex 기본 펫, agy A 다리 해파리, opencode 외눈 커서, hermes 날개 전령, 그리고 세션을 구분하는 모자.
//
// 캐릭터 몸 색은 하니스 고유색이라 여기 박아 둔다. 상태 말풍선 색은 테마에서 오므로 부르는 쪽이 넘긴다.

import { SPRITE_W, SPRITE_H } from './boardLayout.ts';
import { HAT_ROWS, HAT_POM, type Hat } from './boardHats.ts';

export type SpriteHarness = 'claude' | 'codex' | 'agy' | 'opencode' | 'hermes';
/** 화면 상태. 'quiet'는 코드의 'unknown'이다. 'closed'는 탭이 닫힌 세션이다. */
export type SpriteState = 'running' | 'waiting' | 'done' | 'failed' | 'quiet' | 'idle' | 'closed';

export interface StatePalette {
  run: string;
  wait: string;
  done: string;
  quiet: string;
  idle: string;
  fail: string;
}

const W = SPRITE_W;
const H = SPRITE_H;

const COL = {
  clay: '#d97757',
  eye: '#1b1b22',
  cxB: '#5a7bff',
  cxD: '#3c55c9',
  cxS: '#1a2147',
  cxC: '#7ff3ff',
  bellHi: '#f4f7ff',
  bell: '#dde5fb',
  bellLo: '#c3cff2',
  hollow: '#4b5187',
  tent: '#d9e2fb',
  tentTip: '#f4f7ff',
  jEye: '#262a52',
  rim: ['#4f8bff', '#e8505b', '#f7b52b', '#3fbf6f'],
  shine: '#ffffff',
};

/** 그리기에 쓰는 캔버스 기능만. 시험이 DOM 타입 없이 가짜 캔버스로 부른다. */
export interface SpriteCtx {
  fillStyle: unknown;
  globalAlpha: number;
  fillRect(x: number, y: number, w: number, h: number): void;
  clearRect(x: number, y: number, w: number, h: number): void;
}
type Ctx = SpriteCtx;
type Palette = typeof COL;

// 닫힌 카드의 캐릭터 색 (docs/spec/02_requirements.md 2.7절, 색 코드 K1·X3·A4). 밝기를 따른 회색으로 바꾼다.
// claude는 몸만, codex는 몸통만(화면·얼굴은 그대로), agy는 로고 테두리만 남기고 나머지를 한 단계 어두운 회색으로.
function greyOf(hex: string, dark = false): string {
  const n = parseInt(hex.slice(1), 16);
  let l = 0.299 * (n >> 16) + 0.587 * ((n >> 8) & 255) + 0.114 * (n & 255);
  if (dark) l = l * 0.55 + 10;
  const v = Math.round(l).toString(16).padStart(2, '0');
  return `#${v}${v}${v}`;
}
const COL_CLOSED: Palette = {
  ...COL,
  clay: greyOf(COL.clay),
  cxB: greyOf(COL.cxB),
  cxD: greyOf(COL.cxD),
  bellHi: greyOf(COL.bellHi, true),
  bell: greyOf(COL.bell, true),
  bellLo: greyOf(COL.bellLo, true),
  hollow: greyOf(COL.hollow, true),
  tent: greyOf(COL.tent, true),
  tentTip: greyOf(COL.tentTip, true),
  jEye: greyOf(COL.jEye, true),
  shine: greyOf(COL.shine, true),
};


function px(ctx: Ctx, x: number, y: number, w: number, h: number, c: string): void {
  ctx.fillStyle = c;
  ctx.fillRect(Math.round(x), Math.round(y), w, h);
}

function grid(ctx: Ctx, rows: string[], pal: Record<string, string>, ox: number, oy: number, ys = 1): void {
  for (let y = 0; y < rows.length; y++) {
    const r = rows[y];
    for (let x = 0; x < r.length; x++) {
      const c = pal[r[x]];
      if (c) px(ctx, ox + x, oy + y * ys, 1, ys, c);
    }
  }
}

function hat(ctx: Ctx, h: Hat | undefined, cx: number, topY: number): void {
  if (!h) return;
  const rows = HAT_ROWS[h.shape];
  grid(ctx, rows, { h: h.color, p: HAT_POM }, Math.round(cx - rows[0].length / 2), topY - rows.length);
}

// 작은 픽셀 글자
const GLYPH: Record<string, string[]> = {
  '!': ['#', '#', '#', '.', '#'],
  '?': ['###', '..#', '.##', '...', '.#.'],
  z: ['###', '..#', '.#.', '#..', '###'],
  ok: ['....#', '...#.', '#.#..', '.#...'],
  x: ['#...#', '.#.#.', '..#..', '.#.#.', '#...#'],
};

function glyph(ctx: Ctx, g: string, ox: number, oy: number, c: string): void {
  const rows = GLYPH[g];
  for (let y = 0; y < rows.length; y++)
    for (let x = 0; x < rows[y].length; x++) if (rows[y][x] === '#') px(ctx, ox + x, oy + y, 1, 1, c);
}

function bubble(ctx: Ctx, state: SpriteState, f: number, p: StatePalette): void {
  if (state === 'waiting' && f % 8 < 6) glyph(ctx, '!', W - 4, 2, p.wait);
  if (state === 'quiet') glyph(ctx, '?', W - 5, 2, p.quiet);
  if (state === 'done') glyph(ctx, 'ok', W - 6, 3, p.done);
  // 실패는 자세를 바꾸지 않고 움직이지 않는다. 말풍선 X만 단다.
  if (state === 'failed') glyph(ctx, 'x', W - 6, 2, p.fail);
  if (state === 'idle') {
    const t = f % 16;
    glyph(ctx, 'z', W - 5, 8 - Math.floor(t / 4), p.idle);
    if (t >= 8) {
      // 시안의 두 번째 z는 첫 z보다 옅은 회색이다. 테마 색을 옅게 써서 같은 관계를 둔다.
      ctx.globalAlpha = 0.55;
      glyph(ctx, 'z', W - 9, 12 - Math.floor((t - 8) / 4), p.idle);
      ctx.globalAlpha = 1;
    }
  }
}

// ── claude: Clawd ─────────────────────────────────────────────
// 블록 문자 한 칸을 2×2로 쪼갠 18×5 격자. 터미널 글자칸이 세로로 길어 행을 두 배로 그린다.
const CL = {
  top: '...############...',
  topArms: '.#.############.#.',
  eyes: {
    open: '...##e######e##...',
    left: '...#e######e###...',
    right: '...###e######e#...',
    closed: '...############...',
  } as Record<string, string>,
  mid: '.################.',
  midNoArms: '...############...',
  low: '...############...',
  feet: {
    both: '....#.#....#.#....',
    left: '....#.#...........',
    right: '...........#.#....',
  } as Record<string, string>,
};

function drawClaude(ctx: Ctx, state: SpriteState, f: number, p: StatePalette, col: Palette, hh?: Hat): void {
  const ox = 4;
  let oy = H - 3 - 10;
  let eyes = 'open';
  let arms = 'down';
  let feet = 'both';
  if (state === 'running') {
    feet = f % 4 < 2 ? 'left' : 'right';
    if (f % 2) oy -= 1;
  }
  if (state === 'waiting') {
    arms = 'up';
    if (f % 6 < 3) oy -= 1;
  }
  if (state === 'done') eyes = f % 24 < 12 ? 'left' : 'right';
  if (state === 'quiet') eyes = f % 32 < 16 ? 'open' : 'left';
  if (state === 'idle') eyes = 'closed';
  let eyeRow = CL.eyes[eyes];
  if (arms === 'up') eyeRow = '.#.' + eyeRow.slice(3, 15) + '.#.';
  const rows = [
    arms === 'up' ? CL.topArms : CL.top,
    eyeRow,
    arms === 'up' ? CL.midNoArms : CL.mid,
    CL.low,
    CL.feet[feet],
  ];
  grid(ctx, rows, { '#': col.clay, e: col.eye }, ox, oy, 2);
  if (eyes === 'closed') {
    px(ctx, ox + 4, oy + 3, 2, 1, col.eye);
    px(ctx, ox + 12, oy + 3, 2, 1, col.eye);
  }
  hat(ctx, hh, ox + 9, oy);
  bubble(ctx, state, f, p);
}

// ── codex: 구름 머리 화면 얼굴 ──────────────────────────────────
const CX_BASE = [
  '....BBB..BBB....',
  '..BBBBBBBBBBBB..',
  '.BBBBBBBBBBBBBB.',
  '.BBSSSSSSSSSSBB.',
  'BBSSSSSSSSSSSSBB',
  'BBSSSSSSSSSSSSBB',
  'BBSSSSSSSSSSSSBB',
  'BBSSSSSSSSSSSSBB',
  '.BSSSSSSSSSSSSB.',
  '.BBSSSSSSSSSSBB.',
  '..BBBBBBBBBBBB..',
  '....DBBBBBBD....',
  '...DBBcBcBBBD...',
  '..DDBBBBBBBBDD..',
  '....BBBBBBBB....',
  '....BB....BB....',
];
const CX_FACE: Record<string, Array<[number, number]>> = {
  prompt: [[4, 5], [5, 6], [4, 7]],
  cursor: [[8, 7], [9, 7], [10, 7], [11, 7]],
  sleep: [[4, 6], [6, 6], [5, 7], [9, 6], [11, 6], [10, 7]],
  happy: [[5, 5], [4, 6], [6, 6], [10, 5], [9, 6], [11, 6]],
  tall: [[5, 5], [5, 6], [5, 7], [10, 5], [10, 6], [10, 7]],
  dots: [[5, 6], [10, 6]],
};

function drawCodex(ctx: Ctx, state: SpriteState, f: number, p: StatePalette, col: Palette, hh?: Hat): void {
  const ox = 5;
  let oy = H - 3 - 16;
  const rows = CX_BASE.map((r) => r.split(''));
  const put = (list: Array<[number, number]>): void => {
    list.forEach(([x, y]) => {
      rows[y][x] = 'c';
    });
  };
  if (state === 'running') {
    put(CX_FACE.prompt);
    if (f % 6 < 3) put(CX_FACE.cursor);
    if (f % 4 >= 2) oy -= 1;
  }
  if (state === 'waiting') {
    put(CX_FACE.tall);
    if (f % 6 < 3) oy -= 1;
  }
  if (state === 'done') put(CX_FACE.happy);
  if (state === 'quiet') put(CX_FACE.dots);
  if (state === 'idle') put(CX_FACE.sleep);
  grid(ctx, rows.map((r) => r.join('')), { B: col.cxB, D: col.cxD, S: col.cxS, c: col.cxC }, ox, oy);
  hat(ctx, hh, ox + 8, oy);
  bubble(ctx, state, f, p);
}

// ── agy: A 다리 해파리 ──────────────────────────────────────────
// 양 끝 촉수 두 가닥을 굵고 길게 벌려 A의 두 다리로, 테두리 띠를 A의 가로획으로 쓴다.
const JELLY = {
  bellH: 6,
  half: (y: number): number => Math.max(2, Math.round(6 * Math.sqrt(Math.max(0, 1 - Math.pow((5 - y) / 6, 2))))),
  tentacles: [
    { x: -5, len: 13, w: 2 },
    { x: -1, len: 4, w: 1 },
    { x: 1, len: 5, w: 1 },
    { x: 4, len: 13, w: 2 },
  ],
  spread: 0.7,
};
const AMP: Partial<Record<SpriteState, number>> = { running: 1.5, done: 0.8, quiet: 0.4, idle: 0 };

function drawJelly(ctx: Ctx, state: SpriteState, f: number, p: StatePalette, col: Palette, hh?: Hat): void {
  const v = JELLY;
  const cx = 13;
  const sleeping = state === 'idle';
  const bobCycle = [0, 0, -1, -1, -2, -2, -1, -1];
  let top = 3;
  if (state === 'running' || state === 'quiet') top += bobCycle[f % 8];
  if (state === 'done') top += bobCycle[Math.floor(f / 2) % 8];
  const restLen = H - 1 - (top + v.bellH + 1);
  if (sleeping) top = H - 2 - v.bellH - 4;
  const pulse = state === 'running' && f % 6 >= 3 ? -1 : 0;
  const amp = AMP[state] ?? 0.5;
  const rimY = top + v.bellH;

  // 촉수
  v.tentacles.forEach((t, i) => {
    const len = sleeping ? Math.min(4, t.len) : Math.min(t.len, restLen);
    const spread = sleeping ? 1.6 : v.spread;
    for (let s = 1; s <= len; s++) {
      const k = s / Math.max(1, t.len);
      const sway = Math.round(Math.sin(f * 0.6 + i * 1.3 + s * 0.55) * amp * k);
      let x = cx + t.x + Math.round(t.x * spread * k) + sway;
      let y = rimY + s;
      if (sleeping) {
        y = Math.min(y, H - 2);
        if (s > 2) x += Math.sign(t.x || 1) * (s - 2);
      }
      px(ctx, x, y, t.w, 1, s === len ? col.tentTip : col.tent);
    }
  });
  // 갓 아래 그늘
  const hb = v.half(v.bellH - 1) + pulse;
  px(ctx, cx - hb + 2, rimY + 1, hb * 2 - 3, 1, col.hollow);
  px(ctx, cx - hb + 4, rimY + 2, Math.max(1, hb * 2 - 7), 1, col.hollow);
  // 갓
  for (let y = 0; y < v.bellH; y++) {
    const hh = v.half(y) + (y >= v.bellH / 2 ? pulse : 0);
    const c = y < 2 ? col.bellHi : y < v.bellH - 2 ? col.bell : col.bellLo;
    px(ctx, cx - hh, top + y, hh * 2 + 1, 1, c);
  }
  px(ctx, cx - Math.max(0, v.half(2) - 1), top + 2, 1, 1, col.shine);
  // 테두리 = 로고 그라데이션
  const rh = v.half(v.bellH - 1) + pulse + 1;
  for (let x = -rh; x <= rh; x++) {
    const idx = Math.min(3, Math.floor(((x + rh) / (2 * rh + 1)) * 4));
    px(ctx, cx + x, rimY, 1, 1, col.rim[idx]);
  }
  // 눈
  const ey = rimY - 2;
  if (sleeping) {
    px(ctx, cx - 4, ey, 2, 1, col.jEye);
    px(ctx, cx + 3, ey, 2, 1, col.jEye);
  } else if (state === 'done') {
    for (const x of [cx - 3, cx + 3]) {
      px(ctx, x, ey - 1, 1, 1, col.jEye);
      px(ctx, x - 1, ey, 1, 1, col.jEye);
      px(ctx, x + 1, ey, 1, 1, col.jEye);
    }
  } else {
    px(ctx, cx - 3, ey - 1, 1, 2, col.jEye);
    px(ctx, cx + 3, ey - 1, 1, 2, col.jEye);
  }
  hat(ctx, hh, cx + 1, top);
  bubble(ctx, state, f, p);
}

// ── opencode: 외눈 커서 ─────────────────────────────────────────
// 공식 로고의 네모 틀에 다리를 달았다. 틀 안의 회색 칸이 눈이다(docs/plan/mockups/desktop/13_opencode_character.html).
const EYE = { frame: '#f4f2f2', edge: '#c9c4c4', inside: '#1a1717', eye: '#a9a4a4', glint: '#ffffff' };
type EyePalette = typeof EYE;
const EYE_CLOSED: EyePalette = { ...EYE, frame: '#8b8989', edge: '#757373', eye: '#6a6868', glint: '#a5a3a3' };
// 밝은 테마는 공식 밝은 로고처럼 틀과 안쪽을 뒤집는다.
const EYE_LIGHT: EyePalette = { frame: '#17181c', edge: '#3a3b40', inside: '#fdfcfc', eye: '#77747a', glint: '#ffffff' };
const EYE_LIGHT_CLOSED: EyePalette = { ...EYE_LIGHT, frame: '#9b9a9c', edge: '#b0afb1', eye: '#b0afb1' };
/** 일하는 중에 눈이 오가는 자리. */
const EYE_SWEEP = [0, 1, 2, 3, 4, 4, 3, 2, 1, 0];

function drawEye(ctx: Ctx, state: SpriteState, f: number, p: StatePalette, c: EyePalette, hh?: Hat): void {
  const run = state === 'running';
  const ox = 6;
  const oy = H - 4 - 14 - (run && f % 4 >= 2 ? 1 : 0);
  [ox + 2, ox + 10].forEach((x, i) => {
    const lifted = run && f % 4 < 2 === (i === 0);
    px(ctx, x, H - 4, 2, lifted ? 1 : 2, c.edge);
    px(ctx, x - 1, H - 2, 4, 1, c.edge);
  });
  px(ctx, ox, oy, 14, 14, c.frame);
  px(ctx, ox, oy + 13, 14, 1, c.edge);
  px(ctx, ox + 3, oy + 3, 8, 8, c.inside);
  if (state === 'idle') px(ctx, ox + 4, oy + 8, 6, 1, c.eye);
  else {
    const x = ox + 3 + (run ? EYE_SWEEP[f % 10] : state === 'quiet' ? (f % 32 < 16 ? 1 : 3) : 2);
    px(ctx, x, oy + 5, 4, 5, c.eye);
    px(ctx, x + 1, oy + 6, 2, 2, c.glint);
  }
  hat(ctx, hh, ox + 7, oy);
  bubble(ctx, state, f, p);
}

// ── hermes: 날개 전령 ───────────────────────────────────────────
// 흰 날개로 떠 있는 둥근 노란 몸이다(docs/plan/mockups/desktop/16_hermes_character.html).
const BIRD = { gold: '#ffcf33', low: '#c8961e', high: '#fff0a8', wing: '#ffffff', wingLow: '#cfd6e6', eye: '#2a2118' };
type BirdPalette = typeof BIRD;
const BIRD_LIGHT: BirdPalette = { ...BIRD, gold: '#f0b41c', low: '#b98710', wing: '#dfe5f2', wingLow: '#a9b4cc' };
const BIRD_CLOSED: BirdPalette = { gold: '#9a9a9a', low: '#707070', high: '#b4b4b4', wing: '#a8a8a8', wingLow: '#828282', eye: '#2a2a2a' };
const BIRD_BODY = [
  '...gggggg...',
  '.gghhgggggg.',
  '.ghhggggggg.',
  'gggggggggggg',
  'gggggggggggg',
  'gggggggggggg',
  'gggggggggggg',
  'gggggggggggd',
  '.gggggggggd.',
  '.ddggggggdd.',
  '...dddddd...',
];
const WING_UP = ['WW....', 'WWWW..', 'VWWWWW', '.VWWWW', '..VWWW', '....VW'];
const WING_MID = ['......', 'WWWWWW', 'VWWWWW', '.VVWWW', '...VVW'];
const WING_DOWN = ['......', '...WWW', '..WWWW', '.WWWWV', '.WWWV.', '.WWV..', '.WV...'];
const BIRD_BOB = [0, 0, -1, -1, -2, -2, -1, -1];

function drawBird(ctx: Ctx, state: SpriteState, f: number, p: StatePalette, c: BirdPalette, hh?: Hat): void {
  const resting = state === 'idle';
  const run = state === 'running';
  const ox = 7;
  const lift = run ? BIRD_BOB[f % 8] : state === 'failed' ? 2 : BIRD_BOB[Math.floor(f / 2) % 8];
  const oy = resting ? H - 13 : H - 19 + lift;
  const wing =
    resting || state === 'failed'
      ? WING_DOWN
      : run
        ? [WING_UP, WING_MID, WING_DOWN, WING_MID][f % 4]
        : [WING_UP, WING_MID, WING_MID, WING_UP][Math.floor(f / 4) % 4];
  const wy = oy + (wing === WING_UP ? 0 : 2);
  const feathers = { W: c.wing, V: c.wingLow };
  grid(ctx, wing, feathers, ox - 5, wy);
  grid(ctx, wing.map((r) => [...r].reverse().join('')), feathers, ox + 11, wy);
  grid(ctx, BIRD_BODY, { g: c.gold, d: c.low, h: c.high }, ox, oy);
  if (resting) {
    px(ctx, ox + 2, oy + 6, 2, 1, c.eye);
    px(ctx, ox + 8, oy + 6, 2, 1, c.eye);
  } else {
    const look = state === 'done' ? (f % 24 < 12 ? -1 : 1) : state === 'quiet' ? (f % 32 < 16 ? 0 : -1) : 0;
    px(ctx, ox + 3 + look, oy + 5, 1, 2, c.eye);
    px(ctx, ox + 8 + look, oy + 5, 1, 2, c.eye);
    px(ctx, ox + 3, oy + 11, 2, 2, c.low);
    px(ctx, ox + 7, oy + 11, 2, 2, c.low);
  }
  hat(ctx, hh, ox + 6, oy);
  bubble(ctx, state, f, p);
}

/** 한 프레임을 그린다. 캔버스는 SPRITE_W×SPRITE_H 픽셀이어야 한다. `light`는 밝은 테마다. */
export function drawSprite(ctx: Ctx, harness: SpriteHarness, state: SpriteState, frame: number, p: StatePalette, hh?: Hat, light = false): void {
  ctx.clearRect(0, 0, W, H);
  // 닫힌 세션은 쉬는 중 자세를 멈춘 한 장으로, 말풍선 없이 회색으로 그린다. 모자는 세션을 가르므로 색을 둔다.
  const closed = state === 'closed';
  const st: SpriteState = closed ? 'idle' : state;
  const f = closed ? 0 : frame;
  const pal = closed ? { ...p, idle: 'transparent' } : p;
  const col = closed ? COL_CLOSED : COL;
  if (harness === 'claude') drawClaude(ctx, st, f, pal, col, hh);
  else if (harness === 'codex') drawCodex(ctx, st, f, pal, col, hh);
  else if (harness === 'opencode') drawEye(ctx, st, f, pal, light ? (closed ? EYE_LIGHT_CLOSED : EYE_LIGHT) : closed ? EYE_CLOSED : EYE, hh);
  else if (harness === 'hermes') drawBird(ctx, st, f, pal, closed ? BIRD_CLOSED : light ? BIRD_LIGHT : BIRD, hh);
  // agy는 승인 대기가 없다(승인 훅이 없다). 값이 와도 일하는 중으로 그린다.
  else drawJelly(ctx, st === 'waiting' ? 'running' : st, f, pal, col, hh);
}
