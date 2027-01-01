import { hostOs } from '@ergane/ui/platform';
import { WINDOWS_TEXT_FONT } from '../../ui/fontNames';
// 코드 그래프의 캔버스(spec/02 6.13절). 점의 자리와 보는 자리를 쥐고, 바뀐 것이 있을 때만 다시 그린다. 화면 틀과 core 요청은
// GraphScreen.tsx가 맡는다.
import type { GraphFileResult } from '@ergane/ui/protocol';
import { COLUMN, localLayout, type LocalLayout } from './local';
import { COLORED, PALETTES, folderGroups, type Dot, type GraphStyle, type Level } from './style';

/** 가리키거나 누른 점. */
export type Target = { kind: 'file'; index: number } | { kind: 'function'; index: number };

export interface Camera {
  x: number;
  y: number;
  /** 화면 픽셀 / 그래프 단위. */
  k: number;
}

export interface GraphData {
  files: readonly { path: string; symbols: number }[];
  links: readonly (readonly [number, number])[];
}

interface Focus {
  index: number;
  file: GraphFileResult;
  layout: LocalLayout;
  /** 이어진 파일의 순번. */
  around: Set<number>;
  fn: number | null;
}

/** 밝게 남길 것. `functions`가 `null`이면 함수는 모두 밝다. */
interface Lit {
  files: Set<number>;
  functions: Set<number> | null;
  /** 가운데에 둔 함수. 마우스를 올린 함수, 없으면 고른 함수다. 둘은 똑같이 그린다. */
  fn: number | null;
  /** 마우스를 올린 파일. */
  over: number | null;
}

const BACK = '#191919';
const FONT = hostOs === 'windows' ? WINDOWS_TEXT_FONT : '-apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", sans-serif';
const MOVE_MS = 500;
/** 마우스를 올리고 뗄 때 화면이 바뀌는 시간. */
const GLOW_MS = 140;
/** 워커가 보낸 자리로 다가가는 빠르기. */
const CHASE_MS = 45;
/** 화면을 열고 점이 퍼지는 동안은 이만큼 느리게 시작한다. */
const OPEN_MS = 450;
/** 로컬 그래프에서 나머지 파일이 벌어지는 배수. */
const APART = 1.6;
const FUNCTION_R = 4.2;
const AROUND_R = 7;
/** 제목과 단추가 놓인 화면 머리의 높이. 이름을 붙이지 않는다. */
const HEAD = 100;
/** 고르거나 마우스를 올린 점의 선의 진하기. */
const HIT_ALPHA = 0.55;
/** 선이 이보다 많으면 가늘게 긋는다. */
const CROWD = 40;
/** 함수나 이어진 파일 사이가 화면에서 이보다 좁아지면 이름을 숨긴다. */
const NAMES_FROM = 45;
/** 한 번에 긋는 선의 수. 아주 긴 길 하나보다 나눠 긋는 것이 빠르다. */
const CHUNK = 1500;
/** 제목이 차지하는 위쪽. */
const TOP = 96;
/** 이름을 붙이는 폴더 묶음의 수. */
const NAMED = 8;

const ease = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
const mix = (a: number, b: number, t: number) => a + (b - a) * t;

export class GraphScene {
  private ctx: CanvasRenderingContext2D;
  private width = 0;
  private height = 0;
  private frame = 0;

  private files: GraphData['files'] = [];
  private links: GraphData['links'] = [];
  private index = new Map<string, number>();
  private names: string[] = [];
  private degree = new Int32Array(0);
  private level: Level[] = [];
  private radius = new Float32Array(0);
  private group: (number | null)[] = [];
  private groups: { name: string; files: number[] }[] = [];
  /** 이어진 것이 많은 차례의 파일. 이름을 이 차례로 붙인다. */
  private byDegree: number[] = [];

  /** 전체 그래프의 자리. */
  private base = new Float32Array(0);
  /** 지금 자리, 움직임의 처음과 끝. */
  private at = new Float32Array(0);
  private from = new Float32Array(0);
  private to = new Float32Array(0);

  private cam: Camera = { x: 0, y: 0, k: 1 };
  private camFrom: Camera = { x: 0, y: 0, k: 1 };
  private camTo: Camera = { x: 0, y: 0, k: 1 };
  /** 움직임이 끝났을 때의 배율. 점의 크기와 이름을 이것에 견줘 정한다. */
  private rest = 1;
  private moving: number | null = null;
  /** 워커가 보낸 자리로 다가가는 중이면 앞 장을 그린 때다. */
  private chasing: number | null = null;
  /** 끌고 있는 점과 그 자리. */
  private held: { index: number; x: number; y: number } | null = null;
  /** 사용자가 옮기거나 확대하기 전에는 배치가 자라는 동안 전체가 보이게 따라간다. */
  private follow = true;
  /** 자리를 한 번이라도 받았다. */
  private placed = false;
  private opened = -Infinity;

  private focus: Focus | null = null;
  private hover: Target | null = null;
  /** 마우스를 올리거나 떼기 직전의 화면. 새 화면으로 서서히 바뀐다. */
  private before: HTMLCanvasElement | null = null;
  private beforeAt = 0;
  private matches: { files: Set<number>; functions: Set<string> } | null = null;
  private style: GraphStyle = 'mono';

  constructor(private canvas: HTMLCanvasElement) {
    this.ctx = canvas.getContext('2d')!;
  }

  dispose(): void {
    cancelAnimationFrame(this.frame);
  }

  // ─── 자료 ───

  setData(data: GraphData): void {
    const { files, links } = data;
    this.files = files;
    this.links = links;
    this.index = new Map(files.map((f, i) => [f.path, i]));
    const names = new Map<string, number>();
    const last = (p: string, parts: number) => p.split('/').slice(-parts).join('/');
    for (const f of files) names.set(last(f.path, 1), (names.get(last(f.path, 1)) ?? 0) + 1);
    this.names = files.map((f) => last(f.path, names.get(last(f.path, 1))! > 1 ? 2 : 1));
    this.degree = new Int32Array(files.length);
    for (const [a, b] of links) {
      this.degree[a]++;
      this.degree[b]++;
    }
    this.byDegree = [...files.keys()].sort((a, b) => this.degree[b] - this.degree[a] || a - b);
    const most = Math.max(1, this.degree[this.byDegree[0]] ?? 1);
    const bright = this.degree[this.byDegree[Math.floor(files.length * 0.02)]] ?? 0;
    const some = this.degree[this.byDegree[Math.floor(files.length * 0.12)]] ?? 0;
    this.level = files.map((_, i) => {
      const d = this.degree[i];
      return d === 0 ? 0 : d > bright ? 3 : d > some ? 2 : 1;
    });
    // 파일이 아주 많으면 점이 서로를 덮지 않게 작게 그린다.
    const size = Math.min(1, Math.max(0.45, Math.sqrt(1500 / files.length)));
    this.radius = Float32Array.from(this.degree, (d) => size * (d === 0 ? 1.7 : 1.9 + 6.1 * Math.sqrt(d / most)));
    this.group = files.map(() => null);
    const paths = files.map((f) => f.path);
    folderGroups(paths)
      .slice(0, COLORED)
      .forEach((g, k) => g.files.forEach((i) => (this.group[i] = k)));
    const short = (folder: string) => last(folder, folder.split('/').at(-2) === 'src' ? 1 : 2);
    this.groups = folderGroups(paths, NAMED * 2)
      .map((g) => ({ name: short(g.folder), files: g.files.filter((i) => this.degree[i] > 0) }))
      .filter((g) => g.name !== '' && g.files.length >= Math.max(3, files.length * 0.03))
      .slice(0, NAMED);
    this.base = new Float32Array(files.length * 2);
    this.at = new Float32Array(files.length * 2);
    this.from = new Float32Array(files.length * 2);
    this.to = new Float32Array(files.length * 2);
    this.dropHover();
    this.focus = null;
    this.matches = null;
    this.moving = null;
    this.chasing = null;
    this.held = null;
    this.placed = false;
    this.follow = true;
  }

  /** 배치가 나아갔다. 부드럽게 따라간다. `now`면 바로 놓는다. */
  setPositions(at: Float32Array, now = false): void {
    const first = !this.placed;
    this.placed = true;
    if (first && !now) this.opened = performance.now();
    const f = this.focus?.index;
    const [px, py] = f === undefined ? [0, 0] : [this.base[f * 2], this.base[f * 2 + 1]];
    this.base.set(at);
    if (f !== undefined) this.shift(this.base[f * 2] - px, this.base[f * 2 + 1] - py);
    if (this.held) {
      this.base[this.held.index * 2] = this.held.x;
      this.base[this.held.index * 2 + 1] = this.held.y;
    }
    if (this.focus) this.placeLocal(this.focus);
    else this.to.set(this.base);
    if (now) this.at.set(this.to);
    else if (this.moving === null) this.chasing ??= performance.now();
    if (!this.focus) {
      if (this.follow) {
        this.camTo = this.wholeView();
        // 처음에는 모두 가운데에 있다가 퍼진다.
        if (first || now) this.cam = { ...this.camTo };
        this.rest = this.camTo.k;
      }
    }
    this.invalidate();
  }

  /** 펼친 파일이 배치에서 옮겨 간 만큼 모두를 함께 옮긴다. 보던 화면은 그대로다. */
  private shift(dx: number, dy: number): void {
    for (const list of [this.at, this.from]) {
      for (let i = 0; i < list.length; i += 2) {
        list[i] += dx;
        list[i + 1] += dy;
      }
    }
    for (const c of [this.cam, this.camFrom, this.camTo]) {
      c.x += dx;
      c.y += dy;
    }
  }

  positions(): Map<string, [number, number]> {
    return new Map(this.files.map((f, i) => [f.path, [this.base[i * 2], this.base[i * 2 + 1]]]));
  }

  setStyle(style: GraphStyle): void {
    this.style = style;
    this.invalidate();
  }

  setMatches(paths: { files: Iterable<string>; functions: Iterable<string> } | null): void {
    this.matches = paths && {
      files: new Set([...paths.files].map((p) => this.index.get(p)).filter((i) => i !== undefined)),
      functions: new Set(paths.functions),
    };
    this.invalidate();
  }

  // ─── 고르기 ───

  fileIndex(path: string): number | undefined {
    return this.index.get(path);
  }

  filePath(index: number): string {
    return this.files[index].path;
  }

  focused(): { path: string; fn: number | null } | null {
    return this.focus && { path: this.files[this.focus.index].path, fn: this.focus.fn };
  }

  /** 파일을 펼친다. 확대까지 한 번에 움직인다. 이미 펼친 파일이면 새 내용으로 바꾸고 보던 자리는 그대로 둔다. */
  openFile(index: number, file: GraphFileResult): void {
    const same = this.focus?.index === index;
    const layout = localLayout(file, (path) => {
      const i = this.index.get(path);
      if (i === undefined) return 0;
      return Math.atan2(this.base[i * 2 + 1] - this.base[index * 2 + 1], this.base[i * 2] - this.base[index * 2]);
    });
    const around = new Set([...layout.around.keys()].map((p) => this.index.get(p)).filter((i) => i !== undefined));
    this.focus = { index, file, layout, around, fn: null };
    this.dropHover();
    this.placeLocal(this.focus);
    if (same) {
      this.at.set(this.to);
      return this.invalidate();
    }
    const room = Math.min(this.width, this.height - TOP);
    // 이어진 파일이 아주 많아도 고른 파일의 원은 화면의 절반은 차지하게 한다.
    const k = Math.min(1.8, Math.max(room / (2 * (layout.outside + 6)), room / (4 * layout.radius)));
    this.move({ x: this.base[index * 2], y: this.base[index * 2 + 1] - TOP / 3 / k, k });
  }

  selectFunction(fn: number | null): void {
    if (!this.focus) return;
    this.focus.fn = fn;
    this.invalidate();
  }

  functionAt(index: number): { name: string; line: number } | undefined {
    return this.focus?.file.functions[index];
  }

  /** 선택을 풀고 전체가 보이게 한다. */
  showWhole(): void {
    this.focus = null;
    this.dropHover();
    this.follow = true;
    this.to.set(this.base);
    this.move(this.wholeView());
  }

  /** 선택만 푼다. 보던 자리와 배율은 그대로다. */
  release(): void {
    if (!this.focus) return;
    this.settle();
    this.focus = null;
    this.dropHover();
    this.to.set(this.base);
    this.move({ ...this.cam });
    this.rest = this.wholeView().k;
  }

  /** 보던 자리. 색인이 바뀌어 다시 그린 뒤 `restore`로 되살린다. */
  view(): { camera: Camera; rest: number; follow: boolean } {
    return { camera: { ...(this.moving === null ? this.cam : this.camTo) }, rest: this.rest, follow: this.follow };
  }

  /** 움직임을 건너뛰고 보던 자리로 간다. */
  restore(v: { camera: Camera; rest: number; follow: boolean }): void {
    this.moving = null;
    this.at.set(this.to);
    this.cam = { ...v.camera };
    this.rest = v.rest;
    this.follow = v.follow;
    this.invalidate();
  }

  private placeLocal(f: Focus): void {
    const px = this.base[f.index * 2];
    const py = this.base[f.index * 2 + 1];
    for (let i = 0; i < this.files.length; i++) {
      const near = f.around.has(i) ? f.layout.around.get(this.files[i].path) : undefined;
      if (i === f.index || near) {
        this.to[i * 2] = px + (near?.x ?? 0);
        this.to[i * 2 + 1] = py + (near?.y ?? 0);
        continue;
      }
      const dx = this.base[i * 2] - px;
      const dy = this.base[i * 2 + 1] - py;
      const d = Math.hypot(dx, dy) || 1;
      const away = (f.layout.outside + d * APART) / d;
      this.to[i * 2] = px + dx * away;
      this.to[i * 2 + 1] = py + dy * away;
    }
  }

  /** 지금 자리에서 `to`와 `camera`로 움직이기 시작한다. */
  private move(camera: Camera): void {
    this.from.set(this.at);
    this.camFrom = { ...this.cam };
    this.camTo = camera;
    this.rest = camera.k;
    this.moving = performance.now();
    this.invalidate();
  }

  private wholeView(): Camera {
    if (this.files.length === 0 || !this.width) return { x: 0, y: 0, k: 1 };
    let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
    for (let i = 0; i < this.files.length; i++) {
      x0 = Math.min(x0, this.base[i * 2]);
      x1 = Math.max(x1, this.base[i * 2]);
      y0 = Math.min(y0, this.base[i * 2 + 1]);
      y1 = Math.max(y1, this.base[i * 2 + 1]);
    }
    const k = Math.min(2.2, (this.width - 80) / (x1 - x0 + 1), (this.height - TOP - 40) / (y1 - y0 + 1));
    return { x: (x0 + x1) / 2, y: (y0 + y1) / 2 - (TOP - 40) / 2 / k, k };
  }

  // ─── 보는 자리 ───

  resize(width: number, height: number): void {
    this.width = width;
    this.height = height;
    this.fitPixels();
    if (this.follow && !this.focus && this.moving === null) {
      this.cam = this.wholeView();
      this.rest = this.cam.k;
    }
    this.draw(performance.now());
  }

  /** 캔버스의 픽셀 수를 화면에 맞춘다. 창을 다른 모니터로 옮기면 크기는 그대로인데 이것만 바뀐다. */
  private fitPixels(): number {
    const ratio = window.devicePixelRatio || 1;
    const [w, h] = [Math.round(this.width * ratio), Math.round(this.height * ratio)];
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }
    return ratio;
  }

  /** 사용자가 손대면 움직임은 끝까지 간 것으로 하고 그 자리에서 이어 간다. */
  private settle(): void {
    this.follow = false;
    this.before = null;
    if (this.moving === null) return;
    this.moving = null;
    this.at.set(this.to);
    this.cam = { ...this.camTo };
  }

  pan(dx: number, dy: number): void {
    this.settle();
    this.cam.x -= dx / this.cam.k;
    this.cam.y -= dy / this.cam.k;
    this.invalidate();
  }

  /** 점을 화면의 한 자리로 끈다. 그래프에서의 자리를 돌려준다. */
  hold(index: number, sx: number, sy: number): [number, number] {
    this.settle();
    const x = (sx - this.width / 2) / this.cam.k + this.cam.x;
    const y = (sy - this.height / 2) / this.cam.k + this.cam.y;
    this.held = { index, x, y };
    for (const list of [this.base, this.to, this.at]) {
      list[index * 2] = x;
      list[index * 2 + 1] = y;
    }
    this.invalidate();
    return [x, y];
  }

  letGo(): void {
    this.held = null;
  }

  zoom(factor: number, sx: number, sy: number): void {
    this.settle();
    const k = Math.min(this.rest * 40, Math.max(this.rest * 0.05, this.cam.k * factor));
    const grow = 1 / this.cam.k - 1 / k;
    this.cam.x += (sx - this.width / 2) * grow;
    this.cam.y += (sy - this.height / 2) * grow;
    this.cam.k = k;
    this.invalidate();
  }

  // ─── 마우스 ───

  pick(sx: number, sy: number): Target | null {
    let best: Target | null = null;
    let near = Infinity;
    const look = (pick: Target, x: number, y: number, r: number) => {
      const d = Math.hypot(x - sx, y - sy);
      if (d > Math.max(r + 3, 7) || d >= near) return;
      near = d;
      best = pick;
    };
    const f = this.focus;
    if (f) {
      f.layout.functions.forEach((_, i) => {
        const [x, y] = this.functionSpot(f, i, 1);
        look({ kind: 'function', index: i }, x, y, this.functionRadius());
      });
      if (best) return best;
    }
    for (let i = 0; i < this.files.length; i++) {
      if (i === f?.index) continue;
      look({ kind: 'file', index: i }, this.sx(this.at[i * 2]), this.sy(this.at[i * 2 + 1]), this.dotRadius(i));
    }
    return best;
  }

  setHover(p: Target | null): void {
    // 움직이는 동안 마우스 밑을 지나간 점은 올린 것이 아니다.
    if (this.moving !== null) p = null;
    if (p?.kind === this.hover?.kind && p?.index === this.hover?.index) return;
    this.hover = p;
    this.before = document.createElement('canvas');
    this.before.width = this.canvas.width;
    this.before.height = this.canvas.height;
    if (this.canvas.width && this.canvas.height) this.before.getContext('2d')!.drawImage(this.canvas, 0, 0);
    this.beforeAt = performance.now();
    this.invalidate();
  }

  private dropHover(): void {
    this.hover = null;
    this.before = null;
  }

  /** 점 하나와 이어진 파일과 함수. 자기도 든다. */
  private reach(p: Target): Lit {
    const f = this.focus;
    const files = new Set<number>();
    const functions = new Set<number>();
    if (p.kind === 'function') {
      functions.add(p.index);
      for (const c of f!.file.calls) {
        if (c.from === p.index) functions.add(c.to);
        if (c.to === p.index) functions.add(c.from);
      }
      for (const l of f!.file.links) if (l.function === p.index) files.add(this.index.get(l.path) ?? -1);
      return { files, functions, fn: p.index, over: null };
    }
    files.add(p.index);
    for (const [a, b] of this.links) {
      if (a === p.index) files.add(b);
      if (b === p.index) files.add(a);
    }
    if (f) for (const l of f.file.links) if (l.function !== undefined && l.path === this.files[p.index].path) functions.add(l.function);
    return { files, functions, fn: null, over: p.index };
  }

  // ─── 그리기 ───

  private invalidate(): void {
    if (!this.frame) this.frame = requestAnimationFrame((now) => this.draw(now));
  }

  private sx = (x: number) => (x - this.cam.x) * this.cam.k + this.width / 2;
  private sy = (y: number) => (y - this.cam.y) * this.cam.k + this.height / 2;

  /** 확대하면 점도 커지되 배율만큼 커지지는 않는다. */
  private dotScale(): number {
    return Math.min(4, Math.max(0.45, Math.sqrt(this.cam.k / this.rest)));
  }

  /** 화면에 그리는 파일 점의 반지름. */
  private dotRadius(i: number): number {
    const f = this.focus;
    if (!f?.around.has(i)) return this.radius[i] * this.dotScale();
    return Math.min(AROUND_R * this.dotScale(), f.layout.beside * this.cam.k * 0.2);
  }

  /** 함수가 아주 많은 파일에서도 점이 서로 붙지 않는다. */
  private functionRadius(): number {
    return Math.min(FUNCTION_R * this.dotScale(), COLUMN * this.cam.k * 0.2);
  }

  private functionSpot(f: Focus, i: number, open: number): [number, number] {
    const s = f.layout.functions[i];
    return [this.sx(this.at[f.index * 2] + s.x * open), this.sy(this.at[f.index * 2 + 1] + s.y * open)];
  }

  private draw(now: number): void {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
    let open = 1;
    if (this.moving !== null) {
      const t = Math.min(1, (now - this.moving) / MOVE_MS);
      open = ease(Math.max(0, t));
      for (let i = 0; i < this.at.length; i++) this.at[i] = mix(this.from[i], this.to[i], open);
      const k = this.camFrom.k * Math.pow(this.camTo.k / this.camFrom.k, open);
      this.cam = { x: mix(this.camFrom.x, this.camTo.x, open), y: mix(this.camFrom.y, this.camTo.y, open), k };
      if (t >= 1) this.moving = null;
      else this.invalidate();
    }
    if (this.moving !== null) this.chasing = null;
    else if (this.chasing !== null) this.chase(now);
    const { ctx, width, height } = this;
    if (!width || !height) return;
    const ratio = this.fitPixels();
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.clearRect(0, 0, width, height);
    if (!this.files.length) return;
    ctx.lineCap = 'butt';
    const p = PALETTES[this.style];
    const f = this.focus;
    const lit = this.lit();
    const over = lit?.over ?? null;

    // 파일 사이의 선.
    const dim = f ? mix(p.edge.alpha, 0, open) : lit ? p.edge.faint : p.edge.alpha;
    const link = (add: (x0: number, y0: number, x1: number, y1: number) => void, a: number, b: number) =>
      add(this.sx(this.at[a * 2]), this.sy(this.at[a * 2 + 1]), this.sx(this.at[b * 2]), this.sy(this.at[b * 2 + 1]));
    // 펼친 파일의 선은 drawFile이 긋는다.
    const own = (a: number, b: number) => a === f?.index || b === f?.index;
    if (dim > 0) this.lines(p.edge.color, dim, p.edge.width, (add) => this.links.forEach(([a, b]) => own(a, b) || link(add, a, b)));

    // 점. 모양이 같은 것끼리 모아 한 번에 칠한다.
    const batches = new Map<string, { dot: Dot; at: number[] }>();
    const put = (dot: Dot, x: number, y: number, r: number) => {
      if (x < -20 || y < -20 || x > width + 20 || y > height + 20) return;
      const key = `${dot.fill}${dot.ring?.color ?? ''}`;
      let b = batches.get(key);
      if (!b) batches.set(key, (b = { dot, at: [] }));
      b.at.push(x, y, r);
    };
    const flush = () => {
      for (const b of batches.values()) this.dots(b.dot, b.at);
      batches.clear();
    };
    const found = this.matches !== null && over === null && (lit?.fn ?? null) === null;
    const files = (wanted: boolean) => {
      for (let i = 0; i < this.files.length; i++) {
        const on = lit ? lit.files.has(i) : true;
        if (on !== wanted || i === f?.index) continue;
        const dot = i === over || (on && found) ? { fill: '#ffffff' } : on ? p.dot(f?.around.has(i) ? 3 : this.level[i], this.group[i]) : p.faint;
        put(dot, this.sx(this.at[i * 2]), this.sy(this.at[i * 2 + 1]), this.dotRadius(i));
      }
      flush();
    };
    const functions = (wanted: boolean) => {
      f?.layout.functions.forEach((_, i) => {
        const on = lit!.functions?.has(i) ?? true;
        if (i === lit!.fn || on !== wanted) return;
        const [x, y] = this.functionSpot(f, i, open);
        put(on ? p.dot(2, this.group[f.index]) : p.faint, x, y, this.functionRadius() * open);
      });
      flush();
    };
    // 흐린 선, 흐린 점, 밝은 선, 밝은 점의 차례로 쌓는다. 흐린 점이 밝은 선을 끊지 않는다.
    const drawHits = f && this.drawFile(f, open, lit!);
    files(false);
    functions(false);
    if (over !== null) {
      const near = this.links.filter(([a, b]) => (a === over || b === over) && !own(a, b));
      const crowd = Math.min(1, Math.sqrt(CROWD / near.length));
      this.lines('#ffffff', HIT_ALPHA, Math.max(0.8, 1.8 * crowd), (add) => near.forEach(([a, b]) => link(add, a, b)));
    } else if (lit && !f) {
      this.lines(p.call, 1, 1.15, (add) => this.links.forEach(([a, b]) => lit.files.has(a) && lit.files.has(b) && link(add, a, b)));
    }
    drawHits?.();
    files(true);
    functions(true);
    if (f && lit!.fn !== null) {
      const [x, y] = this.functionSpot(f, lit!.fn, open);
      const r = this.functionRadius() * 1.5 * open;
      this.dots({ fill: BACK }, [x, y, r + 5]);
      this.dots({ fill: '#ffffff' }, [x, y, r]);
    }
    this.labels(p.text, open, lit);

    if (!this.before) return;
    const left = 1 - Math.max(0, now - this.beforeAt) / GLOW_MS;
    if (left <= 0) return void (this.before = null);
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    // 두 화면을 겹치지 않고 비율대로 섞는다. 그냥 겹치면 둘 다 있는 선이 잠깐 더 밝아진다.
    ctx.globalCompositeOperation = 'destination-in';
    ctx.globalAlpha = 1 - left;
    ctx.fillRect(0, 0, this.canvas.width, this.canvas.height);
    ctx.globalCompositeOperation = 'lighter';
    ctx.globalAlpha = left;
    ctx.drawImage(this.before, 0, 0);
    ctx.globalCompositeOperation = 'source-over';
    ctx.globalAlpha = 1;
    this.invalidate();
  }

  /** 워커가 보낸 자리로 조금 다가간다. 자리가 띄엄띄엄 와도 끊기지 않는다. */
  private chase(now: number): void {
    const pace = CHASE_MS + OPEN_MS * Math.exp(-(now - this.opened) / OPEN_MS);
    const part = 1 - Math.exp(-Math.max(0, now - this.chasing!) / pace);
    let far = 0;
    for (let i = 0; i < this.at.length; i++) {
      const d = this.to[i] - this.at[i];
      far = Math.max(far, Math.abs(d));
      this.at[i] += d * part;
    }
    let camera = 0;
    if (this.follow && !this.focus) {
      const { cam, camTo } = this;
      camera = Math.max(Math.abs(camTo.x - cam.x), Math.abs(camTo.y - cam.y)) * cam.k + Math.abs(camTo.k / cam.k - 1) * this.width;
      this.cam = { x: mix(cam.x, camTo.x, part), y: mix(cam.y, camTo.y, part), k: mix(cam.k, camTo.k, part) };
    }
    this.chasing = now;
    // 화면에서 4분의 1픽셀보다 가까우면 다 온 것이다.
    if (far * this.cam.k < 0.25 && camera < 0.25) {
      this.at.set(this.to);
      if (this.follow && !this.focus) this.cam = { ...this.camTo };
      this.chasing = null;
    } else this.invalidate();
  }

  /** 밝게 남길 것. 고른 것도 올린 것도 찾는 것도 없으면 `null`(모두 밝다). */
  private lit(): Lit | null {
    const f = this.focus;
    if (this.hover) return this.reach(this.hover);
    if (f && f.fn !== null) return this.reach({ kind: 'function', index: f.fn });
    if (!this.matches) return f && { files: f.around, functions: null, fn: null, over: null };
    const { files, functions: names } = this.matches;
    if (!f) return { files, functions: null, fn: null, over: null };
    const path = this.files[f.index].path;
    const functions = f.file.functions.flatMap((x, i) => (names.has(`${path}:${x.line}`) ? [i] : []));
    return { files, functions: new Set(functions), fn: null, over: null };
  }

  /** 펼친 파일의 원과 함수 선. 가운데에 둔 점의 선은 긋지 않고, 그것을 긋는 함수를 돌려준다. */
  private drawFile(f: Focus, open: number, lit: Lit): () => void {
    const { ctx } = this;
    const { fn, over } = lit;
    const p = PALETTES[this.style];
    const cx = this.sx(this.at[f.index * 2]);
    const cy = this.sy(this.at[f.index * 2 + 1]);
    const r = mix(this.radius[f.index], f.layout.radius * this.cam.k, open);
    ctx.beginPath();
    ctx.arc(cx, cy, r, 0, Math.PI * 2);
    ctx.fillStyle = `rgba(255, 255, 255, ${mix(0.9, 0.03, open)})`;
    ctx.fill();
    ctx.strokeStyle = `rgba(255, 255, 255, ${over !== null && !lit.files.has(f.index) ? 0.12 : 0.4})`;
    ctx.lineWidth = 1;
    ctx.stroke();

    const chosen = fn !== null || over !== null || this.matches !== null;
    const groups = new Map<string, { like: string; width: number; color: string; alpha: number; dash: boolean; at: number[] }>();
    /** 같은 밝기로 보여야 하는 선의 수. */
    const counts = new Map<string, number>();
    /** `hit`은 가운데에 둔 점의 선이다. */
    const add = (kind: 'call' | 'in', hit: boolean, certain: boolean, a: [number, number], b: [number, number]) => {
      // 가운데에 둔 점의 선은 안팎을 가리지 않고 같은 색과 굵기다.
      const like = hit ? 'hit' : kind;
      counts.set(like, (counts.get(like) ?? 0) + 1);
      const key = `${like}${certain}`;
      let g = groups.get(key);
      if (!g) {
        const alpha = hit ? HIT_ALPHA : chosen ? 0.07 : kind === 'call' ? 1 : 0.62;
        g = { like, width: hit ? 1.8 : kind === 'call' ? 1.6 : 1.2, color: hit ? '#ffffff' : p.call, alpha: alpha * open, dash: !certain, at: [] };
        groups.set(key, g);
      }
      g.at.push(...a, ...b);
    };
    const reaches = new Set(f.file.links.flatMap((l) => (l.function === undefined ? [] : [l.path])));
    // 저쪽 함수 여럿이 같은 함수를 부르면 자리가 같은 선이 여럿이다. 겹치면 굵어 보이므로 하나만, 확실한 것을 먼저 긋는다.
    const drawn = new Set<string>();
    for (const l of [...f.file.links].sort((a, b) => Number(b.certain) - Number(a.certain))) {
      const same = `${l.function ?? ''}:${l.path}`;
      if (drawn.has(same)) continue;
      drawn.add(same);
      const i = this.index.get(l.path);
      if (i === undefined || (l.function === undefined && reaches.has(l.path))) continue;
      const far: [number, number] = [this.sx(this.at[i * 2]), this.sy(this.at[i * 2 + 1])];
      let near: [number, number];
      if (l.function !== undefined) near = this.functionSpot(f, l.function, open);
      else {
        // 함수와 관계없는 것(import)은 원 둘레까지만 잇는다.
        const d = Math.hypot(far[0] - cx, far[1] - cy) || 1;
        near = [cx + ((far[0] - cx) * r) / d, cy + ((far[1] - cy) * r) / d];
      }
      add('in', i === over || (fn !== null && l.function === fn), l.certain, far, near);
    }
    for (const c of f.file.calls) {
      if (c.from === c.to) continue;
      add('call', fn !== null && (c.from === fn || c.to === fn), c.certain, this.functionSpot(f, c.from, open), this.functionSpot(f, c.to, open));
    }
    const draw = (hits: boolean) => {
      for (const g of [...groups.values()].sort((a, b) => a.width - b.width)) {
        if ((g.like === 'hit') !== hits) continue;
        // 선이 많으면 겹쳐서 점과 이름을 덮으므로 그만큼 가늘게 긋는다. 가운데에 둔 점의 선은 수와 관계없이 같은 색이고, 나머지는 옅게도 한다.
        const crowd = Math.min(1, Math.sqrt(CROWD / counts.get(g.like)!));
        ctx.setLineDash(g.dash ? [3, 4] : []);
        this.lines(g.color, g.alpha * (hits ? 1 : Math.max(0.12, crowd)), Math.max(0.8, g.width * crowd), (line) => {
          for (let i = 0; i < g.at.length; i += 4) line(g.at[i], g.at[i + 1], g.at[i + 2], g.at[i + 3]);
        });
      }
      ctx.setLineDash([]);
    };
    draw(false);
    return () => draw(true);
  }

  private lines(color: string, alpha: number, width: number, each: (add: (x0: number, y0: number, x1: number, y1: number) => void) => void): void {
    const { ctx, width: w, height: h } = this;
    ctx.strokeStyle = color;
    ctx.globalAlpha = alpha;
    ctx.lineWidth = width;
    let n = 0;
    ctx.beginPath();
    each((x0, y0, x1, y1) => {
      // 화면의 같은 쪽 바깥에만 있는 선은 보이지 않는다.
      if ((x0 < 0 && x1 < 0) || (y0 < 0 && y1 < 0) || (x0 > w && x1 > w) || (y0 > h && y1 > h)) return;
      ctx.moveTo(x0, y0);
      ctx.lineTo(x1, y1);
      if (++n < CHUNK) return;
      ctx.stroke();
      ctx.beginPath();
      n = 0;
    });
    ctx.stroke();
    ctx.globalAlpha = 1;
  }

  private dots(dot: Dot, at: readonly number[]): void {
    const { ctx } = this;
    ctx.beginPath();
    for (let i = 0; i < at.length; i += 3) {
      ctx.moveTo(at[i] + at[i + 2], at[i + 1]);
      ctx.arc(at[i], at[i + 1], at[i + 2], 0, Math.PI * 2);
    }
    ctx.fillStyle = dot.fill;
    ctx.fill();
    if (!dot.ring) return;
    ctx.globalAlpha = dot.ring.alpha;
    ctx.strokeStyle = dot.ring.color;
    ctx.lineWidth = dot.ring.width;
    ctx.stroke();
    ctx.globalAlpha = 1;
  }

  /** 이름. 밝게 남긴 것에만 붙인다. 중요한 것부터 붙이고, 이미 붙인 것과 겹치면 건너뛴다. */
  private labels(color: string, open: number, lit: Lit | null): void {
    const { ctx, width, height } = this;
    const taken: [number, number, number, number][] = [[0, 0, width, HEAD]];
    ctx.textAlign = 'center';
    ctx.textBaseline = 'alphabetic';
    ctx.lineJoin = 'round';
    ctx.strokeStyle = BACK;
    ctx.lineWidth = 5;
    const write = (text: string, x: number, y: number, opts: { size?: number; bold?: boolean; color?: string; force?: boolean } = {}): boolean => {
      if (x < -60 || y < -10 || x > width + 60 || y > height + 20) return false;
      const size = opts.size ?? 11.5;
      ctx.font = `${opts.bold ? 600 : 400} ${size}px ${FONT}`;
      const w = ctx.measureText(text).width / 2 + 3;
      const box: [number, number, number, number] = [x - w, y - size, x + w, y + 3];
      if (!opts.force && taken.some((b) => b[0] < box[2] && b[2] > box[0] && b[1] < box[3] && b[3] > box[1])) return false;
      taken.push(box);
      ctx.strokeText(text, x, y);
      ctx.fillStyle = opts.color ?? color;
      ctx.fillText(text, x, y);
      return true;
    };
    const f = this.focus;
    const zoom = this.cam.k / this.rest;
    const under = (i: number, opts?: Parameters<typeof write>[3]) =>
      write(this.names[i], this.sx(this.at[i * 2]), this.sy(this.at[i * 2 + 1]) + this.dotRadius(i) + 14, opts);

    const { fn, over } = lit ?? { fn: null, over: null };
    const strong = { bold: true, color: '#ffffff', force: true };
    const nameOf = (i: number, opts?: Parameters<typeof write>[3]) => {
      const [x, y] = this.functionSpot(f!, i, open);
      return write(f!.file.functions[i].name, x, y + (i === fn ? this.functionRadius() * 1.5 + 5 : this.functionRadius()) + 12.5, opts);
    };
    const inside = (i: number) => {
      const x = this.sx(this.at[i * 2]);
      const y = this.sy(this.at[i * 2 + 1]);
      return x >= 0 && y >= 0 && x <= width && y <= height;
    };
    if (over !== null) under(over, strong);
    if (f) {
      ctx.globalAlpha = open;
      const chosen = fn !== null || over !== null;
      const top = this.sy(this.at[f.index * 2 + 1]) - f.layout.radius * this.cam.k * open - 10;
      if (over === null || lit!.files.has(f.index)) write(this.names[f.index], this.sx(this.at[f.index * 2]), top, strong);
      if (fn !== null) nameOf(fn, strong);
      const roomy = f.layout.beside * this.cam.k >= NAMES_FROM;
      const named: number[] = [];
      for (const i of f.around) if (lit!.files.has(i) && i !== over && (chosen || roomy) && under(i)) named.push(i);
      // 가운데에 둔 함수와 이어진 저쪽 함수의 이름을 파일 이름 아래에 붙인다. 파일 이름이 모두 자리를 잡은 뒤다.
      for (const i of fn === null ? [] : named) {
        const theirs = f.file.links.filter((l) => l.function === fn && l.name && l.path === this.files[i].path).map((l) => l.name!);
        const y = this.sy(this.at[i * 2 + 1]) + this.dotRadius(i) + 14;
        [...new Set(theirs)].slice(0, 3).forEach((name, n) => write(name, this.sx(this.at[i * 2]), y + 15 * (n + 1), { size: 10.5, color: '#9a9a9a' }));
      }
      if (chosen || COLUMN * this.cam.k >= NAMES_FROM) f.file.functions.forEach((_, i) => i !== fn && (lit!.functions?.has(i) ?? true) && nameOf(i));
      ctx.globalAlpha = 1;
      if (over === null && (fn !== null || !this.matches)) return;
    }
    const some = (count: number) => {
      let left = count;
      for (const i of this.byDegree) {
        if (left <= 0) break;
        if (i === over || i === f?.index || !inside(i) || !(lit?.files.has(i) ?? true)) continue;
        under(i);
        left--;
      }
    };
    if (lit) return some(60);
    if (zoom < 4) {
      for (const g of this.groups) {
        // 묶음의 위쪽 가장자리에 붙인다. 멀리 떨어진 몇 개는 치지 않는다.
        const ys = g.files.map((i) => this.at[i * 2 + 1]).sort((a, b) => a - b);
        const x = g.files.reduce((sum, i) => sum + this.at[i * 2], 0) / g.files.length;
        write(g.name, this.sx(x), this.sy(ys[Math.floor(ys.length * 0.08)]) - 8, { size: 14, bold: true });
      }
    }
    // 확대할수록 덜 이어진 파일의 이름까지 나온다.
    some(Math.min(300, Math.round(4 * Math.pow(Math.max(1, zoom), 2.5))));
  }
}
