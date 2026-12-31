// 노트북 파일(nbformat 4, spec/02 6.3절 노트북 탭)을 셀 목록으로 읽고 다시 쓴다. 모르는 칸(노트북 · 셀 메타데이터, attachments
// 등)은 그대로 들고 있다가 되돌려 쓴다. 쓰는 모양은 Jupyter와 같다 — 키 정렬, 들여쓰기 1칸, 비 ASCII 그대로, 끝 줄바꿈,
// source는 줄 목록 — 그래야 고친 셀만 diff에 나온다.
import { t } from '../../../i18n';
import type { Text } from '../text';
import { parseJson, writeJson } from './json';

export type Json = Record<string, unknown>;
export type CellType = 'code' | 'markdown' | 'raw';

export interface Cell {
  /** 화면이 셀을 가르는 열쇠. 파일의 `id`가 있으면 그것이다. */
  key: string;
  type: CellType;
  source: string;
  /** nbformat 출력 객체 그대로(코드 셀만). */
  outputs: Json[];
  count: number | null;
  /** 위에서 다루지 않는 칸(metadata, id, attachments 등). */
  rest: Json;
}

export interface Notebook {
  cells: Cell[];
  /** cells 밖의 칸(metadata, nbformat, nbformat_minor). */
  rest: Json;
}

const isObject = (v: unknown): v is Json => typeof v === 'object' && v !== null && !Array.isArray(v);

/** nbformat의 여러 줄 글(줄 목록이나 글 하나)을 글 하나로. */
export const joinText = (v: unknown): string => (Array.isArray(v) ? v.filter((x) => typeof x === 'string').join('') : typeof v === 'string' ? v : '');

/** 글을 Jupyter처럼 줄 목록으로(Python `splitlines(True)`와 같은 줄 경계, 줄바꿈은 각 줄 끝에 남는다). */
const splitText = (s: string): string[] =>
  s === '' ? [] : s.split(/(?<=\r\n|\r(?!\n)|[\n\v\f\x1c\x1d\x1e\x85\u2028\u2029])/);

/** nbformat이 줄 목록으로 쓰는 출력 형식(그 밖의 그림 등은 글 하나로 둔다). */
const splitsMime = (mime: string) => mime.startsWith('text/') || mime === 'application/javascript' || mime === 'image/svg+xml';

let seq = 0;
/** 새 셀 id(nbformat 4.5: 영문 · 숫자 · `-` · `_` 1~64자). */
export const newCellId = (): string => `${Date.now().toString(36)}${(seq++).toString(36)}${Math.random().toString(36).slice(2, 6)}`;

/** 노트북 글을 읽는다. nbformat 4가 아니면 오류를 던진다(편집기가 안내로 보인다). */
export function parseNotebook(text: Text): Notebook {
  const raw = parseJson(text);
  if (!isObject(raw) || raw.nbformat !== 4 || !Array.isArray(raw.cells)) throw new Error(t('notebook.unsupported'));
  const { cells, ...rest } = raw;
  return {
    rest,
    cells: (cells as unknown[]).filter(isObject).map((c) => {
      const { cell_type, source, outputs, execution_count, ...cellRest } = c;
      const type: CellType = cell_type === 'code' || cell_type === 'markdown' ? cell_type : 'raw';
      return {
        key: typeof cellRest.id === 'string' ? cellRest.id : newCellId(),
        type,
        source: joinText(source),
        outputs: Array.isArray(outputs) ? outputs.filter(isObject) : [],
        count: typeof execution_count === 'number' ? execution_count : null,
        rest: cell_type === 'code' || cell_type === 'markdown' || cell_type === 'raw' ? cellRest : { ...cellRest, cell_type },
      };
    }),
  };
}

function sortKeys(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(sortKeys);
  if (!isObject(v)) return v;
  const out: Json = {};
  for (const k of Object.keys(v).sort()) out[k] = sortKeys(v[k]);
  return out;
}

/** 출력 하나를 파일 모양으로: 여러 줄 글은 줄 목록으로(Jupyter가 쓰는 모양). */
function outputForFile(o: Json): Json {
  const out: Json = { ...o };
  if (typeof out.text === 'string') out.text = splitText(out.text);
  if (isObject(out.data)) {
    const data: Json = {};
    for (const [mime, value] of Object.entries(out.data)) {
      data[mime] = typeof value === 'string' && splitsMime(mime) ? splitText(value) : value;
    }
    out.data = data;
  }
  return out;
}

/** 셀 하나를 파일의 글로. `cells` 목록 안의 깊이로 들여 쓴다. */
function cellText(c: Cell, minor: number): string[] {
  const cell: Json = { metadata: {}, ...c.rest, cell_type: c.type, source: splitText(c.source) };
  if (minor >= 5 && typeof cell.id !== 'string') cell.id = c.key;
  if (c.type === 'code') {
    cell.outputs = c.outputs.map(outputForFile);
    cell.execution_count = c.count;
  }
  return [...writeJson(sortKeys(cell), 2)];
}

/** 노트북을 Jupyter와 같은 모양의 글로 쓴다. 바뀌지 않은 셀의 글은 다시 만들지 않는다 — 큰 노트북에서 한 셀을 고칠 때마다 모두 쓰지 않게. */
export class NotebookWriter {
  private written = new WeakMap<Cell, { of: Cell; minor: number; text: string[] }>();

  /** 셀이 통째로 바뀌었다(다시 읽기). 셀 안의 객체가 제자리에서 고쳐질 수 있다. */
  forget(): void {
    this.written = new WeakMap();
  }

  private cell(c: Cell, minor: number): string[] {
    const was = this.written.get(c);
    const same = (k: keyof Cell) => was?.of[k] === c[k];
    if (was && was.minor === minor && same('source') && same('outputs') && same('count') && same('type') && same('rest') && same('key')) return was.text;
    const text = cellText(c, minor);
    this.written.set(c, { of: { ...c }, minor, text });
    return text;
  }

  write(nb: Notebook): string[] {
    const minor = typeof nb.rest.nbformat_minor === 'number' ? nb.rest.nbformat_minor : 0;
    const out: string[] = ['{'];
    Object.keys({ ...nb.rest, cells: null })
      .sort()
      .forEach((key, i) => {
        out.push(`${i ? ',' : ''}\n ${JSON.stringify(key)}: `);
        if (key !== 'cells') return void out.push(...writeJson(sortKeys(nb.rest[key]), 1));
        if (nb.cells.length === 0) return void out.push('[]');
        nb.cells.forEach((c, k) => {
          out.push(k ? ',\n  ' : '[\n  ');
          for (const piece of this.cell(c, minor)) out.push(piece);
        });
        out.push('\n ]');
      });
    out.push('\n}\n');
    return out;
  }
}

/** 새 빈 셀. */
export function newCell(type: CellType, minor: number): Cell {
  const key = newCellId();
  return { key, type, source: '', outputs: [], count: null, rest: minor >= 5 ? { id: key, metadata: {} } : { metadata: {} } };
}

/** 셀 종류를 바꾼다. 코드가 아니게 되면 출력과 실행 번호를 버린다(Jupyter와 같다). */
export function withType(cell: Cell, type: CellType): Cell {
  return type === 'code' ? { ...cell, type } : { ...cell, type, outputs: [], count: null };
}
