// 브라우저 탭 웹뷰를 앱 화면 아래에 두는 일의 화면 쪽(spec/03 데스크톱 절, 계획 01 4.4절). 백엔드는 src-tauri/src/browser/layer.rs.
// - 보이는 탭 웹뷰 자리(구멍)를 모아 창 바탕(body::before)과 가운데 면(.stage::before)에 clip-path 구멍을 낸다. 그 자리는 아래
//   웹뷰가 보인다.
// - 위에 뜬 면(.ov · .ovf · [data-layer-hit])과 구멍의 사각형을 백엔드에 알린다. 위에 뜬 면과 구멍 밖의 클릭 · 끌기는 앱 화면이,
//   나머지 구멍 자리는 웹뷰가 받는다.
//   메뉴 · 팝오버 · 확인 창 · 검색 창처럼 바깥을 누르면 닫히는 것이 떠 있는 동안은 창 전체를 앱 화면이 받는다.
// - macOS는 흐림이 있는 면의 조각, Windows는 웹뷰 위에 남길 불투명한 면의 조각을 알린다.
// - 앱 화면과 웹뷰는 다른 프로세스가 그려 같은 장에 바뀌지 않는다. 구멍은 페이지가 그려진 뒤에 내고(WebPage), 웹뷰는 구멍이 닫힌 장이
//   나온 뒤에 치운다(`clearHole`). 어기면 빈 웹뷰나 창 바탕이 구멍으로 한 장 비친다.
// - 창(메인 창과 새 창)마다 따로 한다. 좌표는 모두 그 창의 것이다.
// - 앱 화면의 입력 칸에 초점이 가면 키보드 초점을 앱 화면으로 돌린다(웹뷰를 누른 뒤에는 키가 웹뷰로 간다).
import { invoke } from '@tauri-apps/api/core';
import { hostOs } from '@ergane/ui/platform';
import { overlayOpen } from '../../overlays';
import { everyWindow, isTextField, windowIdOf, type AppWindow } from '../../ui/windows';

export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** 탭 웹뷰 자리. 아래 두 모서리만 둥글다(`radius`). `tail`이면 오른쪽 아래를 둥글리는 대신 분할 카드의 닫기 꼬리 자리를 비운다. */
export interface Hole extends Box {
  radius: number;
  tail?: boolean;
}

/** 웹뷰 위의 면 조각. corners: 둥글릴 모서리 — 1 왼쪽 위, 2 오른쪽 위, 4 왼쪽 아래, 8 오른쪽 아래. */
export interface Glass extends Box {
  radius: number;
  corners: number;
}

const n = (v: number) => Math.round(v * 1000) / 1000;

/** 상자 `box`(창 좌표) 안 기준으로 구멍들을 뚫은 clip-path. 구멍이 없으면 'none'. */
export function holePath(box: Box, holes: Hole[]): string {
  const inside = holes.filter((h) => h.x < box.x + box.width && h.x + h.width > box.x && h.y < box.y + box.height && h.y + h.height > box.y);
  if (inside.length === 0) return 'none';
  const parts = [`M0 0H${n(box.width)}V${n(box.height)}H0Z`];
  for (const h of inside) {
    const x = n(h.x - box.x);
    const y = n(h.y - box.y);
    const r = n(Math.min(h.radius, h.width / 2, h.height / 2));
    const right = n(x + h.width);
    const bottom = n(y + h.height);
    // 닫기 꼬리의 바깥선. shell.css의 .ctag · .card.framed::before 마스크와 같은 모양이다.
    const tail = `V${n(bottom - 36)}A10 10 0 0 1 ${n(right - 10)} ${n(bottom - 26)}H${n(right - 21)}A9 9 0 0 0 ${n(right - 30)} ${n(bottom - 17)}V${n(bottom - 10)}A10 10 0 0 1 ${n(right - 40)} ${bottom}`;
    parts.push(
      h.tail
        ? `M${x} ${y}H${right}${tail}H${n(x + r)}${r > 0 ? `A${r} ${r} 0 0 1 ${x} ${n(bottom - r)}` : ''}Z`
        : r > 0
        ? `M${x} ${y}H${right}V${n(bottom - r)}A${r} ${r} 0 0 1 ${n(right - r)} ${bottom}H${n(x + r)}A${r} ${r} 0 0 1 ${x} ${n(bottom - r)}Z`
        : `M${x} ${y}H${right}V${bottom}H${x}Z`,
    );
  }
  return `path(evenodd, '${parts.join(' ')}')`;
}

/** 둥근 면 `face`가 구멍들과 겹치는 조각. 조각의 모서리가 면의 모서리와 같을 때만 둥글린다. */
export function glassPieces(face: Box, radius: number, holes: Hole[]): Glass[] {
  const out: Glass[] = [];
  for (const h of holes) {
    const x = Math.max(face.x, h.x);
    const y = Math.max(face.y, h.y);
    const right = Math.min(face.x + face.width, h.x + h.width);
    const bottom = Math.min(face.y + face.height, h.y + h.height);
    if (right <= x || bottom <= y) continue;
    const left = x === face.x;
    const top = y === face.y;
    const r = right === face.x + face.width;
    const b = bottom === face.y + face.height;
    const corners = (left && top ? 1 : 0) | (r && top ? 2 : 0) | (left && b ? 4 : 0) | (r && b ? 8 : 0);
    out.push({ x, y, width: right - x, height: bottom - y, radius: corners ? radius : 0, corners });
  }
  return out;
}

const OVERLAY_FACES = '.ov, .ovf, .pk-modal';

/** 창 바탕은 html의 `--layer-win`, 가운데 면은 그 .stage의 `--layer-hole`을 clip-path로 쓴다(theme.css · shell.css). */
function setVar(el: HTMLElement, name: string, value: string): void {
  if (value === 'none') el.style.removeProperty(name);
  else if (el.style.getPropertyValue(name) !== value) el.style.setProperty(name, value);
}

interface Layer {
  holes: Map<string, Hole>;
  /** 닫는 구멍. 닫힌 장이 나오면 `done`을 부르고 뺀다. `drawn`은 닫은 모습을 이미 그렸다는 뜻이다. */
  closing: Map<string, { hole: Hole; drawn: boolean; closed: Promise<void>; done: () => void }>;
  schedule(): void;
}

/** 닫는 구멍 가운데 `which`가 고른 것을 끝낸다. */
function finish(layer: Layer | undefined, which: (hole: Hole, drawn: boolean) => boolean): void {
  for (const [id, { hole, drawn, done }] of layer?.closing ?? []) {
    if (!which(hole, drawn)) continue;
    layer!.closing.delete(id);
    leaving.delete(id);
    done();
  }
}

function createLayer(win: AppWindow): Layer {
  const doc = win.document;
  const holes = new Map<string, Hole>();
  const closing: Layer['closing'] = new Map();
  let raf = 0;
  let sent = '';
  let winPath = '';
  let wasModal = false;

  /** 앱 화면의 입력 칸에 초점이 있는데 키가 앱 화면으로 오지 않고 있다(웹뷰가 키보드를 쥐고 있다). */
  function takeKeyboard(): void {
    if (isTextField(doc.activeElement) && !doc.hasFocus()) void invoke('browser_layer_focus', { window: windowIdOf(win) }).catch(() => undefined);
  }
  // 위에 뜬 면 안의 입력 칸에 초점이 갈 때만 가져온다. 가운데 화면의 칸(터미널 등)이 저절로 초점을 받을 때 웹뷰에서 치던 키를
  // 빼앗지 않게.
  doc.addEventListener(
    'focusin',
    (e) => {
      const target = e.target as Element | null;
      if (target?.closest?.('.ov, .ovf') || overlayOpen(windowIdOf(win))) takeKeyboard();
    },
    true,
  );

  function frame(): void {
    raf = 0;
    const list = [...holes.values()];
    const windows = hostOs === 'windows';
    if (windows) doc.documentElement.toggleAttribute('data-browser-holes', list.length > 0);
    const W = win.innerWidth;
    const H = win.innerHeight;

    // innerWidth · innerHeight는 정수로 잘린 값이라, 그대로 두면 창 오른쪽 · 아래 끝에 바탕이 칠해지지 않은 줄이 남는다.
    const path = holePath({ x: 0, y: 0, width: W + 1, height: H + 1 }, list);
    if (path !== winPath) {
      winPath = path;
      setVar(doc.documentElement, '--layer-win', path);
    }
    for (const stage of doc.querySelectorAll<HTMLElement>('.stage')) {
      const r = stage.getBoundingClientRect();
      setVar(stage, '--layer-hole', holePath({ x: r.left, y: r.top, width: r.width, height: r.height }, list));
    }

    const modal = overlayOpen(windowIdOf(win));
    if (modal && !wasModal) queueMicrotask(takeKeyboard);
    wasModal = modal;
    const hits: [number, number, number, number][] = [];
    const glass: Glass[] = [];
    if (list.length > 0) {
      if (modal) hits.push([0, 0, W, H]);
      const overlays = windows ? `${OVERLAY_FACES}, [data-layer-hit]` : '.ov, .ovf, [data-layer-hit]';
      for (const el of doc.querySelectorAll(overlays)) {
        const r = el.getBoundingClientRect();
        if (r.width <= 0 || r.height <= 0) continue;
        const cs = win.getComputedStyle(el);
        if (cs.visibility === 'hidden') continue;
        const opaqueFace = windows && el.matches(OVERLAY_FACES);
        // Windows는 조각 자체를 입력 영역에 더한다. 면의 사각형까지 보내면 둥근 모서리가 메워진다.
        if (!modal && !opaqueFace && cs.pointerEvents !== 'none') hits.push([n(r.left), n(r.top), n(r.width), n(r.height)]);
        if (opaqueFace || (!windows && cs.backdropFilter && cs.backdropFilter !== 'none')) {
          const face = { x: n(r.left), y: n(r.top), width: n(r.width), height: n(r.height) };
          glass.push(...glassPieces(face, parseFloat(cs.borderTopLeftRadius) || 0, list));
        }
      }
    }
    const shown = list.map((h): [number, number, number, number] => [n(h.x), n(h.y), n(h.width), n(h.height)]);
    const key = JSON.stringify([hits, shown, glass]);
    if (key !== sent) {
      sent = key;
      void invoke('browser_layer_set', { window: windowIdOf(win), hits, holes: shown, glass }).catch(() => undefined);
    }
    const news = [...closing.values()].filter((c) => !c.drawn);
    for (const c of news) c.drawn = true;
    if (news.length > 0) win.requestAnimationFrame(() => finish(layer, (_, drawn) => drawn));
    if (list.length > 0) raf = win.requestAnimationFrame(frame);
  }

  const layer: Layer = {
    holes,
    closing,
    schedule() {
      // 가려졌거나 닫힌 창은 장을 그리지 않는다.
      if (doc.hidden || win.closed) finish(layer, () => true);
      if (!raf) raf = win.requestAnimationFrame(frame);
    },
  };
  doc.addEventListener('visibilitychange', () => doc.hidden && finish(layer, () => true));
  return layer;
}

const layers = new WeakMap<AppWindow, Layer>();
/** 구멍을 낸 탭 → 그 창. */
const placed = new Map<string, AppWindow>();
/** 구멍을 닫는 탭 → 그 층. */
const leaving = new Map<string, Layer>();
everyWindow((win) => () => finish(layers.get(win), () => true));

/** 탭 웹뷰가 `win` 창의 이 자리(창 좌표)에 보인다. 보이는 동안 화면마다 부른다. */
export function setHole(win: AppWindow, id: string, hole: Hole): void {
  if (placed.get(id) !== win) void clearHole(id);
  placed.set(id, win);
  let layer = layers.get(win);
  if (!layer) layers.set(win, (layer = createLayer(win)));
  const cur = layer.holes.get(id);
  if (!cur || cur.x !== hole.x || cur.y !== hole.y || cur.width !== hole.width || cur.height !== hole.height || cur.radius !== hole.radius || cur.tail !== hole.tail) {
    layer.holes.set(id, hole);
    // 앞 탭이 있던 자리를 이 탭이 다 채웠으면 앞 구멍이 닫히기를 기다릴 것이 없다.
    finish(layer, (old) => old.x >= hole.x && old.y >= hole.y && old.x + old.width <= hole.x + hole.width && old.y + old.height <= hole.y + hole.height);
  }
  layer.schedule();
}

/** 탭 웹뷰가 숨거나 닫히거나 다른 창으로 옮겨 간다. 구멍이 닫힌 장이 나오면 끝난다. 웹뷰는 그 뒤에 치운다. */
export function clearHole(id: string): Promise<void> {
  const layer = layers.get(placed.get(id)!);
  placed.delete(id);
  const hole = layer?.holes.get(id);
  if (!layer || !hole) return leaving.get(id)?.closing.get(id)?.closed ?? Promise.resolve();
  layer.holes.delete(id);
  let done!: () => void;
  const closed = new Promise<void>((resolve) => (done = resolve));
  layer.closing.set(id, { hole, drawn: false, closed, done });
  leaving.set(id, layer);
  layer.schedule();
  return closed;
}
