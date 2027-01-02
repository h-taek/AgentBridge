// 표(목업 17): CSV · TSV · JSONL · NDJSON을 편집기와 같은 문서 위에 표로 그린다. 보이는 행과 열만 그린다.
// - 고치기: 치는 대로 문서에 넣는다. 그래서 자동 저장 · 되돌리기 · 닫기 전 저장이 편집기와 같다. 셀 하나를 고친 것은 되돌리기 한 번이다.
// - 자리: 맨 위 줄과 고른 셀을 파일의 줄로 기억해, 행이 늘거나 줄어도 보던 곳이 남는다.
import { batch, createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, untrack } from 'solid-js';
import { editorKeys, matches, resolveBinding } from '../../../commands/registry';
import { createBox, createModel, onKeys, textOf } from '../monaco/setup';
import { joined } from '../text';
import { Virtual, type VirtualHandle } from '../../../ui/virtual';
import { onResize, useWindow, winOf } from '../../../ui/windows';
import { Detail } from './Detail';
import type { Hit } from './find';
import { replaceIn, searcher, type Query } from './match';
import { createTableFind } from './panel';
import { adding, keepReturns } from './raw';
import type { Row } from './row';
import { unitsOf } from './scan';
import { rawOf, type Col, type Source } from './source';
import './table.css';

/** 표의 자리. 원문 편집기와 주고받는다. */
export interface Spot {
  /** 맨 위에 보이는 줄. */
  top: number;
  /** 고른 셀이 시작하는 자리. */
  at: { line: number; column: number } | null;
}

export interface TableHandle {
  focus(): void;
  /** 아직 넣지 않은 글을 문서에 넣는다. */
  settle(): void;
  goToLine(line: number): void;
  spot(): Spot;
}

/** 고치는 중인 셀. */
interface Session {
  line: number;
  /** 열의 자리. 읽을 수 없는 줄을 고치면 -1이다. */
  col: number;
  value: string;
  /** 문서에서 고치는 조각이 시작하는 자리와 지금 원문. */
  at: number;
  raw: string;
  /** 고치기 전 원문. */
  first: string;
  encode: (value: string) => string | null;
  changed: boolean;
}

const MIN_WIDTH = 56;
const MAX_WIDTH = 330;
/** 끌어서 줄일 수 있는 가장 좁은 폭. */
const LEAST = 32;
/** 양옆으로 더 그려 두는 폭. */
const BESIDE = 400;
/** 고치는 칸이 한 번에 보이는 줄 수. */
const EDIT_LINES = 10;
/** 이보다 긴 셀은 웹 엔진의 입력 칸 대신 Monaco로 고친다. */
const LONG = 50_000;
/** 친 글을 원문으로 되돌려 넣는 데 이만큼 넘게 걸리면, 손을 멈췄을 때 넣는다. */
const SLOW_MS = 30;

/** 앱 설정의 편집기 글꼴에서 나온 값들. */
function metrics() {
  const css = getComputedStyle(document.documentElement);
  const size = parseFloat(css.getPropertyValue('--editor-font-size')) || 12;
  const line = Math.round(size * (parseFloat(css.getPropertyValue('--editor-line-height')) || 1.5));
  const pen = document.createElement('canvas').getContext('2d');
  if (pen) pen.font = `${size}px ${css.getPropertyValue('--mono-font').trim() || 'monospace'}`;
  return { line, row: line + 6, char: pen?.measureText('0').width || size * 0.6 };
}

export function TableView(props: {
  source: Source;
  /** 찾기 창이 뜨는 자리. */
  place: HTMLElement;
  start: Spot;
  readOnly: boolean;
  onScrolled: (scrolled: boolean) => void;
  onSave: () => void;
  ref: (handle: TableHandle) => void;
}) {
  const source = untrack(() => props.source);
  const { format, index, find } = source;
  let scroller!: HTMLDivElement;
  const [handle, setHandle] = createSignal<VirtualHandle>();
  const [box, setBox] = createSignal<HTMLDivElement>();
  const [font, setFont] = createSignal(metrics());
  const [cols, setCols] = source.cols;
  const [widths, setWidths] = source.widths;
  const [left, setLeft] = createSignal(0);
  const [view, setView] = createSignal(1000);
  const [picked, setPicked] = createSignal<{ line: number; col: number } | null>(null);
  const [detail, setDetail] = createSignal(false);
  const [session, setSession] = createSignal<Session | null>(null);
  const [wrong, setWrong] = createSignal(false);
  const [query, setQuery] = createSignal<Query | null>(null);
  let topLine = untrack(() => props.start.top);

  // ─── 크기 ───

  /** 줄 번호 칸: 숫자 자리(34px 이상) + 틈 18px + 구분선 1px(편집기와 같다). */
  const numbers = createMemo(() => (source.version(), Math.max(34, Math.ceil(String(source.model.getLineCount()).length * font().char)) + 19));
  const widthOf = (c: Col) => widths().get(c.key) ?? c.width;
  /** 열마다 그 왼쪽까지의 폭. */
  const edges = createMemo(() => {
    const out = [0];
    for (const c of cols()) out.push(out[out.length - 1] + widthOf(c));
    return out;
  });
  const total = () => numbers() + edges()[edges().length - 1];
  const shown = createMemo(
    () => {
      const e = edges();
      const at = (x: number) => {
        let [low, high] = [0, e.length - 1];
        while (low < high) {
          const mid = (low + high) >> 1;
          if (e[mid + 1] > x) high = mid;
          else low = mid + 1;
        }
        return low;
      };
      return [at(left() - BESIDE), Math.min(e.length - 1, at(left() + view() + BESIDE) + 1)];
    },
    undefined,
    { equals: (a, b) => a[0] === b[0] && a[1] === b[1] },
  );
  const shownCols = createMemo(() => Array.from({ length: Math.max(0, shown()[1] - shown()[0]) }, (_, i) => shown()[0] + i));
  const layout = createMemo(() => {
    source.version();
    const [count, h] = [source.count, font().row];
    // 열 이름 줄이 목록 위에 겹쳐 있다. 그만큼 비우고 시작한다.
    return { count, total: (count + 1) * h, topOf: (i: number) => (i + 1) * h, at: (y: number) => Math.min(Math.max(0, Math.floor(y / h) - 1), count - 1) };
  });

  // ─── 색인을 따라간다 ───

  /** 열을 맞춘다. 훑는 동안에는 더하기만 해서, 보던 열이 자리를 옮기거나 사라지지 않는다. */
  const adopt = () => {
    const found = source.columns().columns;
    const names = format === 'jsonl' ? null : source.index.rows > 0 ? source.row(-1) : null;
    const { char } = untrack(font);
    const next = found.map((c, i): Col => {
      const name = names ? (names.slot('', i) >= 0 ? names.value(i) : '') : c.key;
      const width = Math.round(Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, Math.max(c.units, unitsOf(name) * 1.05) * char + 26)));
      return { key: format === 'jsonl' ? c.key : String(i), name, numeric: c.numbers > 0 && c.numbers === c.seen, textOnly: c.strings > 0 && c.strings === c.seen, width };
    });
    const old = untrack(cols);
    if (!index.complete && !old.every((c, i) => next[i]?.key === c.key)) return;
    const pick = untrack(picked);
    // 폭은 열이 처음 나왔을 때 정하고 그 뒤로 바꾸지 않는다.
    const width = new Map(old.map((c) => [c.key, c.width]));
    for (const c of next) c.width = width.get(c.key) ?? c.width;
    batch(() => {
      setCols(next);
      if (pick && pick.col >= 0) {
        const col = next.findIndex((c) => c.key === old[pick.col]?.key);
        setPicked({ line: pick.line, col: col < 0 ? Math.min(pick.col, next.length - 1) : col });
      }
    });
  };
  let gone = false;
  onCleanup(() => (gone = true));
  /** 지금 바뀐 것을 그린 뒤에 한다. 그사이 표가 닫혔으면 하지 않는다. */
  const later = (fn: () => void) => queueMicrotask(() => void (gone || fn()));
  /** 맨 위 줄 안에서 스크롤된 만큼. */
  let inside = 0;
  /** 처음 그렸거나 행의 자리가 바뀌어 아직 맞추지 않았다. 그동안의 스크롤 자리는 옛 행의 것이다. */
  let holding = true;
  /** 맨 위 줄이 그대로 맨 위에 있게 한다. */
  const hold = () => {
    holding = false;
    const list = handle();
    if (!list) return;
    const want = source.rowAt(topLine) * font().row + inside;
    if (Math.abs(list.top() - want) > 0.5) list.go(want);
  };
  createEffect(
    on(
      () => handle()?.top(),
      (y) => {
        if (y === undefined || holding || source.count === 0) return;
        const { row } = font();
        const i = Math.min(Math.floor(y / row), source.count - 1);
        inside = y - i * row;
        topLine = source.row(i).line;
        props.onScrolled(y > 0);
      },
      { defer: true },
    ),
  );
  source.onIndex = () => {
    adopt();
    holding = true;
    later(hold);
  };
  source.onChange = ({ moved, foreign, undone }) => {
    topLine = moved(topLine);
    const p = picked();
    batch(() => {
      if (p) setPicked({ ...p, line: moved(p.line) });
      if (foreign) {
        if (late) clearTimeout(late.timer);
        late = null;
        setSession(null);
      }
    });
    if (undone) later(() => pickPlace(undone.line, undone.column));
  };
  onCleanup(() => {
    source.onIndex = null;
    source.onChange = null;
  });

  // ─── 고르기 ───

  const rowOf = (line: number) => source.rowAt(line);
  const reveal = (row: number, col: number, center = false) => {
    const list = handle();
    if (!list) return;
    const { row: h } = font();
    const [top, height] = [list.top(), scroller.clientHeight];
    const y = row * h;
    if (center) list.go(y - Math.max(0, (height - 2 * h) / 2));
    else if (y < top) list.go(y);
    else if (y + 2 * h > top + height) list.go(y + 2 * h - height);
    if (col < 0) return;
    const [from, to] = [edges()[col], edges()[col + 1]];
    const room = scroller.clientWidth - numbers();
    if (from < scroller.scrollLeft || to - from > room) scroller.scrollLeft = from;
    else if (to > scroller.scrollLeft + room) scroller.scrollLeft = to - room;
  };
  const pick = (row: number, col: number, center = false) => {
    if (source.count === 0) return;
    const r = Math.min(Math.max(0, row), source.count - 1);
    const c = Math.min(Math.max(0, col), Math.max(0, cols().length - 1));
    find.leave();
    setPicked({ line: source.row(r).line, col: c });
    reveal(r, c, center);
  };
  /** 문서의 자리가 든 셀을 고른다. */
  const pickPlace = (line: number, column: number, center = false) => {
    if (source.count === 0) return;
    const i = rowOf(line);
    const row = source.row(i);
    const slot = row.bad ? -1 : row.at(source.model.getOffsetAt({ lineNumber: line, column }) - source.offset(row, 0));
    const col = slot < 0 ? 0 : format === 'jsonl' ? cols().findIndex((c) => c.key === row.nameAt(slot)) : slot;
    const out = i < rowsInView()[0] || i > rowsInView()[1];
    pick(i, col, center || out);
  };
  const rowsInView = () => {
    const { row } = font();
    const top = handle()?.top() ?? 0;
    return [Math.ceil(top / row), Math.floor((top + scroller.clientHeight) / row) - 2];
  };

  // ─── 고치기 ───

  const edit = (row: number, col: number) => {
    if (props.readOnly || row < 0 || row >= source.count) return;
    if (session() && !finish(true)) return;
    const r = source.row(row);
    const c = cols()[col];
    const slot = r.slot(c?.key ?? '', col);
    let next: Pick<Session, 'at' | 'raw' | 'encode' | 'value'>;
    if (r.bad) {
      // 읽을 수 없는 줄은 원문을 고친다.
      next = { at: 0, raw: r.text, value: r.text, encode: (v) => v.replaceAll('\n', ' ') };
    } else if (slot >= 0) {
      const { from, to } = r.range(slot);
      const [raw, value, kind] = [r.text.slice(from, to), r.value(slot), r.kindOf(slot)];
      next = { at: from, raw, value, encode: (v) => rawOf(format, raw, kind, v) };
    } else if (format === 'jsonl') {
      const add = c && adding(r.text, c.key, c.textOnly);
      if (!add) return;
      next = { at: add.at, raw: '', value: '', encode: add.raw };
    } else {
      // 칸이 모자란 행은 그 칸까지 구분자를 채운다.
      const fill = (format === 'csv' ? ',' : '\t').repeat(col - r.count + 1);
      next = { at: r.text.length, raw: '', value: '', encode: (v) => (v === '' ? '' : fill + rawOf(format, '', 0, v)) };
    }
    setWrong(false);
    setSession({ line: r.line, col: r.bad ? -1 : col, changed: false, first: next.raw, ...next, at: source.offset(r, next.at) });
  };
  /** 늦춰 둔 넣기. */
  let late: { timer: ReturnType<typeof setTimeout>; run: () => void } | null = null;
  let took = 0;
  const settle = () => {
    if (!late) return;
    clearTimeout(late.timer);
    const { run } = late;
    late = null;
    run();
  };
  /** 친 글을 문서에 넣는다. 셀이 아주 길어 오래 걸리면 손을 멈췄을 때 넣는다. */
  const type = (s: Session, typed: () => string) => {
    if (late) clearTimeout(late.timer);
    const run = () => {
      late = null;
      const from = performance.now();
      put(s, typed());
      took = performance.now() - from;
    };
    if (took < SLOW_MS) return run();
    late = { timer: setTimeout(run, Math.min(1000, took * 2)), run };
  };
  const put = (s: Session, typed: string) => {
    const same = typed === s.value.replace(/\r\n?/g, '\n');
    const raw = same ? s.first : s.encode(keepReturns(s.value, typed));
    setWrong(raw === null);
    if (raw === null || raw === s.raw) return;
    if (!s.changed) source.model.pushStackElement();
    s.changed = true;
    source.write(s.at, s.raw, raw);
    s.raw = raw;
  };
  /** 고치기를 끝낸다. 깨진 묶음이면 `force`가 아닐 때 끝내지 않는다. */
  function finish(ask: boolean): boolean {
    const s = session();
    if (!s) return true;
    settle();
    if (ask && wrong()) return false;
    if (s.changed) source.model.pushStackElement();
    setSession(null);
    return true;
  }
  const done = () => {
    if (!finish(true)) return false;
    scroller.focus({ preventScroll: true });
    return true;
  };
  const cancel = () => {
    const s = session()!;
    finish(false);
    scroller.focus({ preventScroll: true });
    if (s.changed) void source.model.undo();
  };
  createEffect(() => props.readOnly && finish(false));
  onCleanup(() => finish(false));

  // ─── 찾기 ───

  const colOf = (hit: Hit) => (typeof hit.col === 'string' ? cols().findIndex((c) => c.key === hit.col) : hit.col);
  const show = (hit: Hit) => {
    const [row, col] = [rowOf(hit.line), colOf(hit)];
    setPicked({ line: hit.line, col: Math.max(0, col) });
    const [first, last] = rowsInView();
    reveal(row, col, row < first || row > last);
  };
  const panels = createTableFind(source, untrack(() => props.place), {
    focus: () => scroller.focus({ preventScroll: true }),
    line: () => picked()?.line ?? topLine,
    goTo: (line) => pick(rowOf(line), picked()?.col ?? 0, true),
    show,
    passed: (hit, dir) => {
      const col = picked()?.col;
      return col !== undefined && (colOf(hit) - col) * dir <= 0;
    },
    replace(hit, q, text) {
      const row = source.row(rowOf(hit.line));
      const slot = typeof hit.col === 'string' ? row.slot(hit.col, 0) : hit.col;
      // 행 하나만 떼어 찾으면 그 행이 첫 줄이고, 이름은 그 줄에 나온 순서다.
      const only = { line: 0, col: row.bad ? -1 : slot, nth: hit.nth };
      const [found] = replaceIn(format, row.text, q, text, row.bad ? { from: 0, to: row.text.split('\n').length - 1 } : null, only);
      if (!found) return;
      source.model.pushStackElement();
      source.write(source.offset(row, found.from), row.text.slice(found.from, found.to), found.raw);
      source.model.pushStackElement();
    },
    replaceAll: (q, text) => void source.replaceAll(q, text),
    readOnly: () => props.readOnly,
    onQuery: setQuery,
  });
  onCleanup(() => panels.dispose());

  // ─── 키 ───

  const copy = () => {
    const p = picked();
    if (!p) return;
    const row = source.row(rowOf(p.line));
    const slot = row.slot(cols()[p.col]?.key ?? '', p.col);
    void navigator.clipboard.writeText(row.bad ? row.text : slot < 0 ? '' : row.value(slot));
  };
  const move = (rows: number, columns: number) => {
    const p = picked();
    if (p) pick(rowOf(p.line) + rows, p.col + columns);
    else pick(rowOf(topLine), 0);
  };
  const page = () => Math.max(1, Math.floor(scroller.clientHeight / font().row) - 2);
  const keys: Record<string, () => unknown> = {
    ArrowUp: () => move(-1, 0),
    ArrowDown: () => move(1, 0),
    ArrowLeft: () => move(0, -1),
    ArrowRight: () => move(0, 1),
    PageUp: () => move(-page(), 0),
    PageDown: () => move(page(), 0),
    'Mod+ArrowUp': () => move(-Infinity, 0),
    'Mod+ArrowDown': () => move(Infinity, 0),
    'Mod+ArrowLeft': () => move(0, -Infinity),
    'Mod+ArrowRight': () => move(0, Infinity),
    Enter: () => picked() && edit(rowOf(picked()!.line), picked()!.col),
    'Mod+C': copy,
    'Mod+Z': () => !props.readOnly && void source.model.undo(),
    [resolveBinding(editorKeys.redo)]: () => !props.readOnly && void source.model.redo(),
    'Mod+S': () => props.onSave(),
    ...panels.keys,
    Escape: () => panels.close() || (detail() ? void setDetail(false) : false),
  };
  const onKey = (e: KeyboardEvent) => {
    const key = Object.keys(keys).find((k) => matches(k, e));
    if (!key || keys[key]() === false) return;
    e.preventDefault();
    e.stopPropagation();
  };

  // ─── 마우스 ───

  const placeOf = (target: EventTarget | null) => {
    const row = (target as Element).closest<HTMLElement>('.tb-row');
    if (!row) return null;
    const cell = (target as Element).closest<HTMLElement>('[data-c]');
    return { row: Number(row.dataset.i), col: cell ? Number(cell.dataset.c) : null, number: !!(target as Element).closest('.tb-num') };
  };
  const onDown = (e: MouseEvent) => {
    if (e.button !== 0 || (e.target as Element).closest('.tb-edit')) return;
    const at = placeOf(e.target);
    if (!at) return;
    if (session() && !finish(true)) return e.preventDefault();
    const col = at.col ?? (at.number ? 0 : (picked()?.col ?? 0));
    find.leave();
    setPicked({ line: source.row(at.row).line, col });
    if (at.col !== null) reveal(at.row, at.col);
    if (format !== 'jsonl') return;
    const row = source.row(at.row);
    if (at.number || (at.col !== null && row.isNested(row.slot(cols()[at.col].key, at.col)))) setDetail(true);
  };
  const onDouble = (e: MouseEvent) => {
    const at = placeOf(e.target);
    if (at && !at.number && !(e.target as Element).closest('.tb-edit')) edit(at.row, at.col ?? 0);
  };
  const resize = (e: PointerEvent, c: Col) => {
    e.preventDefault();
    e.stopPropagation();
    const grip = e.currentTarget as HTMLElement;
    const [x, width] = [e.clientX, widthOf(c)];
    grip.setPointerCapture(e.pointerId);
    grip.onpointermove = (m) => setWidths(new Map(widths()).set(c.key, Math.max(LEAST, Math.round(width + m.clientX - x))));
    grip.onpointerup = grip.onpointercancel = () => (grip.onpointermove = null);
  };

  // ─── 그리기 ───

  const read = (i: number): Row | null => (source.version(), i < source.count ? source.row(i) : null);
  /** 폭에 보일 만큼의 글자 수. */
  const fits = (width: number) => Math.ceil(width / font().char) + 20;

  /** 셀 하나의 글. 찾은 곳은 칠한다. */
  const Content = (p: { row: Row; col: number }) => {
    const col = () => cols()[p.col];
    const slot = () => p.row.slot(col()?.key ?? '', p.col);
    const cell = createMemo(() => (col() ? p.row.show(slot(), fits(widthOf(col()))) : { text: '', tone: '' as const }));
    const segments = createMemo(() => paint(p.row, p.col, cell().text));
    return <Text tone={cell().tone} text={cell().text} segments={segments()} />;
  };
  const Text = (p: { tone: string; text: string; segments: Segment[] | null }) => (
    <Show when={p.segments} fallback={<span class={p.tone}>{p.text}</span>}>
      <span class={p.tone}>
        <For each={p.segments}>{(s) => <span classList={{ hit: s.hit, now: s.now }}>{s.text}</span>}</For>
      </span>
    </Show>
  );
  type Segment = { text: string; hit: boolean; now: boolean };
  /** 찾은 곳을 나눈다. 찾은 곳이 줄이거나 잘려 보이지 않으면 보이는 글 전체를 칠한다. */
  const paint = (row: Row, col: number, text: string): Segment[] | null => {
    const q = (source.version(), query());
    if (!q) return null;
    const id = col < 0 ? -1 : format === 'jsonl' ? cols()[col].key : col;
    if (!find.in(row.line).has(id)) return null;
    const now = find.now();
    const nth = now && now.line === row.line && now.col === id ? now.nth : -1;
    const slot = col < 0 ? -1 : row.slot(cols()[col].key, col);
    const out: Segment[] = [];
    let [at, n] = [0, 0];
    if (slot < 0 || !row.isNested(slot)) {
      for (const m of searcher(q)?.(text) ?? []) {
        if (m[0].length === 0) continue;
        out.push({ text: text.slice(at, m.index), hit: false, now: false }, { text: m[0], hit: true, now: n === nth });
        at = m.index + m[0].length;
        n++;
      }
    }
    if (n === 0) return [{ text, hit: true, now: nth >= 0 }];
    return [...out, { text: text.slice(at), hit: false, now: false }];
  };

  /** 고치는 칸. 한글은 웹 엔진의 입력 칸이 그대로 받는다 — 치는 동안 칸의 글을 다시 쓰지 않는다. */
  const Edit = (p: { s: Session }) => {
    let field!: HTMLTextAreaElement;
    const s = untrack(() => p.s);
    const start = s.value.replace(/\r\n?/g, '\n');
    const [lines, setLines] = createSignal(start.split('\n', EDIT_LINES).length);
    const col = () => cols()[s.col];
    const place = () => ({
      left: `${numbers() + (s.col < 0 ? 0 : edges()[s.col])}px`,
      width: `${s.col < 0 ? edges()[edges().length - 1] : widthOf(col())}px`,
      height: `${lines() * (font().line + 5) + 1}px`,
      'line-height': `${font().line + 5}px`,
    });
    const next = (by: number) => done() && move(0, by);
    /** 한글을 치다 누른 Enter는 음절이 끝난 뒤 줄바꿈으로 온다. ⌥Enter만 줄을 바꾼다. */
    const onBreak = (e: InputEvent) => {
      if (e.inputType !== 'insertLineBreak' && e.inputType !== 'insertParagraph') return;
      e.preventDefault();
      e.stopPropagation();
      done();
    };
    const onBlur = () => {
      // 다른 앱으로 옮겨 간 것이면 그대로 둔다.
      if (winOf(scroller).document.hasFocus() && session() === s) finish(true);
    };
    if (start.length > LONG) {
      let host!: HTMLDivElement;
      onMount(() => {
        const model = createModel([start]);
        const editor = createBox(host, model);
        const measure = () => setLines(Math.min(EDIT_LINES, model.getLineCount()));
        measure();
        model.onDidChangeContent(() => {
          measure();
          type(s, () => joined(textOf(model)));
        });
        onKeys(editor, {
          Enter: () => void done(),
          'Alt+Enter': () => editor.trigger('keyboard', 'type', { text: '\n' }),
          Escape: () => cancel(),
          Tab: () => void next(1),
          'Shift+Tab': () => void next(-1),
          'Mod+S': () => props.onSave(),
        });
        editor.onDidBlurEditorText(onBlur);
        host.addEventListener('beforeinput', onBreak, true);
        editor.focus();
        onCleanup(() => {
          settle();
          editor.dispose();
          model.dispose();
        });
      });
      return (
        <div ref={host} class="tb-edit long" classList={{ wrong: wrong() }} data-probe="tab.editor.table.input" style={place()} onKeyDown={(e) => e.stopPropagation()} />
      );
    }
    onMount(() => {
      field.value = start;
      field.focus({ preventScroll: true });
      field.select();
    });
    return (
      <textarea
        ref={field}
        class="tb-edit"
        classList={{ wrong: wrong() }}
        data-probe="tab.editor.table.input"
        style={place()}
        rows={1}
        wrap="off"
        spellcheck={false}
        autocomplete="off"
        autocorrect="off"
        autocapitalize="off"
        aria-label={col()?.name}
        onInput={() => {
          type(s, () => field.value);
          setLines(field.value.split('\n', EDIT_LINES).length);
        }}
        onBeforeInput={onBreak}
        onKeyDown={(e) => {
          e.stopPropagation();
          // 입력기가 처리하는 키(조합 중의 Enter 등)는 건드리지 않는다.
          if (e.keyCode === 229) return;
          if (matches('Enter', e)) done();
          else if (matches('Alt+Enter', e)) field.setRangeText('\n', field.selectionStart, field.selectionEnd, 'end');
          else if (matches('Escape', e)) cancel();
          else if (matches('Tab', e) || matches('Shift+Tab', e)) next(e.shiftKey ? -1 : 1);
          else if (matches('Mod+S', e)) props.onSave();
          else return;
          e.preventDefault();
          if (matches('Alt+Enter', e)) field.dispatchEvent(new InputEvent('input'));
        }}
        onBlur={onBlur}
      />
    );
  };

  onResize(box, () => scroller.clientWidth > 0 && setView(scroller.clientWidth));
  // 다른 창으로 옮겨졌다. 고치던 칸은 친 글을 넣고 닫는다.
  createEffect(on(useWindow(), () => finish(true), { defer: true }));
  onMount(() => {
    setBox(scroller);
    adopt();
    const onFont = () => {
      setFont(metrics());
      later(hold);
    };
    window.addEventListener('ergane:typography', onFont);
    onCleanup(() => window.removeEventListener('ergane:typography', onFont));
    const { at } = props.start;
    // 목록이 그려진 뒤에 자리를 잡는다.
    later(() => {
      hold();
      if (at) pickPlace(at.line, at.column);
    });
  });

  untrack(() => props.ref)({
    focus: () => (session() ? scroller.querySelector<HTMLElement>('.tb-edit textarea, textarea.tb-edit') : scroller)?.focus({ preventScroll: true }),
    settle,
    goToLine: (line) => later(() => pick(rowOf(line), picked()?.col ?? 0, true)),
    spot() {
      const p = picked();
      const top = handle()?.top() === 0 ? 1 : topLine;
      if (!p || source.count === 0) return { top, at: null };
      const row = source.row(rowOf(p.line));
      const slot = row.slot(cols()[p.col]?.key ?? '', p.col);
      const at = source.model.getPositionAt(source.offset(row, slot < 0 ? 0 : row.range(slot).from));
      return { top, at: { line: at.lineNumber, column: at.column } };
    },
  });

  const detailRow = createMemo(() => {
    const p = picked();
    return detail() && p && source.count > 0 ? read(rowOf(p.line)) : null;
  });

  return (
    <div class="tb" style={{ '--tb-row': `${font().row}px`, '--tb-line': `${font().line}px`, '--tb-num': `${numbers()}px` }}>
      <div
        class="tb-scroll"
        ref={scroller}
        tabindex="0"
        data-probe="tab.editor.table"
        onKeyDown={onKey}
        onMouseDown={onDown}
        onDblClick={onDouble}
        onScroll={() => setLeft(scroller.scrollLeft)}
      >
        <div class="tb-head" style={{ width: `${total()}px` }}>
          <div class="tb-num" />
          <div style={{ width: `${edges()[shown()[0]]}px`, 'flex-shrink': 0 }} />
          <For each={shownCols()}>
            {(c) => (
              <div class="tb-cell" classList={{ num: cols()[c]?.numeric }} style={{ width: `${cols()[c] ? widthOf(cols()[c]) : 0}px` }} title={cols()[c]?.name}>
                {cols()[c]?.name}
                <span class="tb-grip" onPointerDown={(e) => resize(e, cols()[c])} />
              </div>
            )}
          </For>
        </div>
        <div style={{ width: `${total()}px` }}>
          <Show when={box()}>
            <Virtual scroller={scroller} layout={layout()} whole={false} ref={setHandle}>
              {(i) => {
                const row = createMemo(() => read(i));
                const on = () => picked() !== null && picked()!.line === row()?.line;
                return (
                  <div class="tb-row" classList={{ on: on(), bad: row()?.bad }} data-i={i}>
                    <div class="tb-num">{row()?.line}</div>
                    <Show when={row()} keyed>
                      {(r) => (
                        <Show
                          when={!r.bad}
                          fallback={
                            <div class="tb-cell" data-c={0} style={{ width: `${edges()[edges().length - 1]}px` }}>
                              <Text tone="" text={r.text.slice(0, fits(total()))} segments={paint(r, -1, r.text.slice(0, fits(total())))} />
                            </div>
                          }
                        >
                          <div style={{ width: `${edges()[shown()[0]]}px`, 'flex-shrink': 0 }} />
                          <For each={shownCols()}>
                            {(c) => (
                              <div
                                class="tb-cell"
                                classList={{ num: cols()[c]?.numeric, cell: on() && picked()!.col === c }}
                                data-c={c}
                                style={{ width: `${cols()[c] ? widthOf(cols()[c]) : 0}px` }}
                              >
                                <Content row={r} col={c} />
                              </div>
                            )}
                          </For>
                        </Show>
                      )}
                    </Show>
                    <Show when={session()?.line === row()?.line ? session() : null} keyed>
                      {(s) => <Edit s={s} />}
                    </Show>
                  </div>
                );
              }}
            </Virtual>
          </Show>
        </div>
      </div>
      <Show when={detailRow()}>
        {(r) => <Detail row={r()} lineHeight={font().line + 4} onStep={(by) => move(by, 0)} onClose={() => setDetail(false)} />}
      </Show>
    </div>
  );
}
