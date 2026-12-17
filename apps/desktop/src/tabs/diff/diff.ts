// 줄 단위 diff 계산(순수 함수). 앞뒤 같은 줄을 먼저 떼고 가운데를 최장 공통 부분열(LCS)로 맞춘다.
// 가운데가 너무 커 표를 만들 수 없으면 가운데 전부를 삭제 뒤 추가로 적는다(줄은 빠지지 않지만 짝이 덜 맞는다).
// 비교는 CR과 마지막 개행까지 본다. git처럼 마지막 개행이 없는 쪽은 '\ No newline at end of file' 줄을 단다.

export type LineKind = 'ctx' | 'add' | 'del' | 'meta';

export interface DiffLine {
  kind: LineKind;
  /** 옛 쪽 줄 번호(1부터). 추가 줄·표시 줄에는 없다. */
  oldNo?: number;
  /** 새 쪽 줄 번호(1부터). 삭제 줄·표시 줄에는 없다. */
  newNo?: number;
  /** 화면에 싣는 글. 줄 끝의 CR은 뺀다. */
  text: string;
  /** `meta` 줄이 붙는 쪽. 양쪽이면 `both`(바뀌지 않은 마지막 줄이 양쪽 다 개행이 없을 때). */
  side?: 'old' | 'new' | 'both';
}

export interface Hunk {
  header: string;
  lines: DiffLine[];
  /** 이 묶음 첫 줄의 자리(전체 줄 목록 안 번호). */
  start: number;
}

export const NO_EOL = '\\ No newline at end of file';

/** 가운데를 표로 맞출 최대 칸 수(옛 줄 수 × 새 줄 수). 넘으면 가운데 전부를 삭제·추가로 적는다. */
const TABLE_MAX = 2_500_000;

/** 글을 줄로 나눈다. CR은 그대로 둔다. `noEol`은 글이 있고 마지막 개행이 없다는 뜻이다. */
export function parseText(text: string | null): { raw: string[]; noEol: boolean } {
  if (!text) return { raw: [], noEol: false };
  const raw = text.split('\n');
  const noEol = raw[raw.length - 1] !== '';
  if (!noEol) raw.pop();
  return { raw, noEol };
}

const display = (line: string) => (line.endsWith('\r') ? line.slice(0, -1) : line);

/** 화면용 줄 목록(끝 개행은 줄을 늘리지 않고 CR은 뺀다). */
export function splitLines(text: string | null): string[] {
  return parseText(text).raw.map(display);
}

export function diffLines(oldText: string | null, newText: string | null): DiffLine[] {
  const A = parseText(oldText);
  const B = parseText(newText);
  // 비교 키: 마지막 줄이 개행 없이 끝나면 키에 표시를 붙여, 같은 글이라도 끝 개행이 다르면 다른 줄로 본다.
  const keyOf = (p: { raw: string[]; noEol: boolean }) => p.raw.map((l, i) => (p.noEol && i === p.raw.length - 1 ? `${l}\u0000` : l));
  const a = keyOf(A);
  const b = keyOf(B);
  const ta = A.raw.map(display);
  const tb = B.raw.map(display);
  const out: DiffLine[] = [];
  let pre = 0;
  while (pre < a.length && pre < b.length && a[pre] === b[pre]) pre++;
  let suf = 0;
  while (suf < a.length - pre && suf < b.length - pre && a[a.length - 1 - suf] === b[b.length - 1 - suf]) suf++;

  let oldNo = 0;
  let newNo = 0;
  const ctx = (text: string) => {
    oldNo++;
    newNo++;
    out.push({ kind: 'ctx', oldNo, newNo, text });
  };
  const del = (text: string) => {
    oldNo++;
    out.push({ kind: 'del', oldNo, text });
  };
  const add = (text: string) => {
    newNo++;
    out.push({ kind: 'add', newNo, text });
  };

  for (let i = 0; i < pre; i++) ctx(ta[i]);
  const na = a.length - pre - suf;
  const nb = b.length - pre - suf;

  if (na * nb > TABLE_MAX) {
    for (let i = pre; i < pre + na; i++) del(ta[i]);
    for (let j = pre; j < pre + nb; j++) add(tb[j]);
  } else {
    // L[i][j] = a[i..]와 b[j..]의 최장 공통 부분열 길이. 앞에서부터 따라가며 같으면 맞추고, 아니면 더 긴 쪽을 버린다.
    const W = nb + 1;
    const L = new Uint32Array((na + 1) * W);
    for (let i = na - 1; i >= 0; i--) {
      for (let j = nb - 1; j >= 0; j--) {
        L[i * W + j] = a[pre + i] === b[pre + j] ? L[(i + 1) * W + j + 1] + 1 : Math.max(L[(i + 1) * W + j], L[i * W + j + 1]);
      }
    }
    let i = 0;
    let j = 0;
    while (i < na && j < nb) {
      if (a[pre + i] === b[pre + j]) {
        ctx(ta[pre + i]);
        i++;
        j++;
      } else if (L[(i + 1) * W + j] >= L[i * W + j + 1]) {
        del(ta[pre + i++]);
      } else {
        add(tb[pre + j++]);
      }
    }
    while (i < na) del(ta[pre + i++]);
    while (j < nb) add(tb[pre + j++]);
  }

  for (let k = 0; k < suf; k++) ctx(ta[a.length - suf + k]);
  return withEolMarks(out, A.noEol, B.noEol);
}

/** 개행 없이 끝난 쪽의 마지막 줄 뒤에 표시 줄을 넣는다. 같은 줄이 양쪽 다 마지막이면 한 번만 넣는다. */
function withEolMarks(ops: DiffLine[], oldNoEol: boolean, newNoEol: boolean): DiffLine[] {
  const lastOld = findLast(ops, (o) => o.oldNo !== undefined);
  const lastNew = findLast(ops, (o) => o.newNo !== undefined);
  const marks: { at: number; side: 'old' | 'new' | 'both' }[] = [];
  if (oldNoEol && newNoEol && lastOld >= 0 && lastOld === lastNew) marks.push({ at: lastOld, side: 'both' });
  else {
    if (oldNoEol && lastOld >= 0) marks.push({ at: lastOld, side: 'old' });
    if (newNoEol && lastNew >= 0) marks.push({ at: lastNew, side: 'new' });
  }
  // 뒤에서부터 넣어야 앞쪽 자리가 밀리지 않는다.
  marks.sort((x, y) => y.at - x.at);
  for (const m of marks) ops.splice(m.at + 1, 0, { kind: 'meta', text: NO_EOL, side: m.side });
  return ops;
}

function findLast<T>(xs: T[], pred: (x: T) => boolean): number {
  for (let i = xs.length - 1; i >= 0; i--) if (pred(xs[i])) return i;
  return -1;
}

/** 바뀐 줄 앞뒤 `context`줄씩을 묶은 묶음들. 바뀐 곳(추가·삭제)이 없으면 빈 목록. */
export function hunks(ops: DiffLine[], context = 3): Hunk[] {
  const changed: number[] = [];
  ops.forEach((o, i) => {
    if (o.kind === 'add' || o.kind === 'del') changed.push(i);
  });
  const out: Hunk[] = [];
  let k = 0;
  while (k < changed.length) {
    const first = Math.max(0, changed[k] - context);
    let last = Math.min(ops.length - 1, changed[k] + context);
    k++;
    // 다음 바뀜의 앞 문맥이 이 묶음의 뒤 문맥과 겹치거나 맞닿으면 한 묶음으로 잇는다.
    while (k < changed.length && changed[k] - context <= last + 1) {
      last = Math.min(ops.length - 1, changed[k] + context);
      k++;
    }
    // 바로 뒤에 붙은 줄 끝 표시는 묶음에 함께 싣는다.
    while (last + 1 < ops.length && ops[last + 1].kind === 'meta') last++;
    const lines = ops.slice(first, last + 1);
    out.push({ header: headerOf(ops, first, lines), lines, start: first });
  }
  return out;
}

function headerOf(ops: DiffLine[], first: number, lines: DiffLine[]): string {
  const oldNos = lines.filter((l) => l.oldNo !== undefined).map((l) => l.oldNo as number);
  const newNos = lines.filter((l) => l.newNo !== undefined).map((l) => l.newNo as number);
  const before = (key: 'oldNo' | 'newNo') => {
    for (let i = first - 1; i >= 0; i--) {
      const v = ops[i][key];
      if (v !== undefined) return v;
    }
    return 0;
  };
  const oldStart = oldNos.length ? oldNos[0] : before('oldNo');
  const newStart = newNos.length ? newNos[0] : before('newNo');
  return `@@ -${oldStart},${oldNos.length} +${newStart},${newNos.length} @@`;
}

/** 묶음의 줄을 나란히 보기 짝으로 바꾼다. 삭제·추가 묶음은 줄 순서대로 짝짓고, 남는 쪽은 null이다. 줄 끝 표시는 그 쪽 칸에 선다. */
export function sideBySide(lines: DiffLine[]): { left: DiffLine | null; right: DiffLine | null }[] {
  const out: { left: DiffLine | null; right: DiffLine | null }[] = [];
  const metaRow = (m: DiffLine) =>
    m.side === 'old'
      ? { left: m, right: null }
      : m.side === 'new'
        ? { left: null, right: m }
        : { left: m, right: m };
  let i = 0;
  while (i < lines.length) {
    if (lines[i].kind === 'ctx') {
      out.push({ left: lines[i], right: lines[i] });
      i++;
      continue;
    }
    if (lines[i].kind === 'meta') {
      out.push(metaRow(lines[i++]));
      continue;
    }
    const dels: DiffLine[] = [];
    const adds: DiffLine[] = [];
    const metas: DiffLine[] = [];
    while (i < lines.length && lines[i].kind !== 'ctx') {
      const l = lines[i++];
      if (l.kind === 'del') dels.push(l);
      else if (l.kind === 'add') adds.push(l);
      else metas.push(l);
    }
    const rows = Math.max(dels.length, adds.length);
    for (let r = 0; r < rows; r++) out.push({ left: dels[r] ?? null, right: adds[r] ?? null });
    for (const m of metas) out.push(metaRow(m));
  }
  return out;
}
