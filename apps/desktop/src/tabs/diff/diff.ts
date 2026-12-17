// 줄 단위 diff 계산(순수 함수). 앞뒤 같은 줄을 먼저 떼고 가운데를 최장 공통 부분열(LCS)로 맞춘다.
// 가운데가 너무 커 표를 만들 수 없으면 가운데 전부를 삭제 뒤 추가로 적는다(줄은 빠지지 않지만 짝이 덜 맞는다).

export type LineKind = 'ctx' | 'add' | 'del';

export interface DiffLine {
  kind: LineKind;
  /** 옛 쪽 줄 번호(1부터). 추가 줄에는 없다. */
  oldNo?: number;
  /** 새 쪽 줄 번호(1부터). 삭제 줄에는 없다. */
  newNo?: number;
  text: string;
}

export interface Hunk {
  header: string;
  lines: DiffLine[];
}

/** 가운데를 표로 맞출 최대 칸 수(옛 줄 수 × 새 줄 수). 넘으면 가운데 전부를 삭제·추가로 적는다. */
const TABLE_MAX = 2_500_000;

/** 글을 줄로 나눈다. 끝 개행은 줄을 하나 더 만들지 않는다. 글이 없으면 줄도 없다. */
export function splitLines(text: string | null): string[] {
  if (!text) return [];
  const lines = text.split('\n');
  if (lines[lines.length - 1] === '') lines.pop();
  return lines.map((l) => (l.endsWith('\r') ? l.slice(0, -1) : l));
}

export function diffLines(oldText: string | null, newText: string | null): DiffLine[] {
  const a = splitLines(oldText);
  const b = splitLines(newText);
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

  for (let i = 0; i < pre; i++) ctx(a[i]);
  const ma = a.slice(pre, a.length - suf);
  const mb = b.slice(pre, b.length - suf);
  const n = ma.length;
  const m = mb.length;

  if (n * m > TABLE_MAX) {
    for (const x of ma) del(x);
    for (const y of mb) add(y);
  } else {
    // L[i][j] = ma[i..]와 mb[j..]의 최장 공통 부분열 길이. 앞에서부터 따라가며 같으면 맞추고, 아니면 더 긴 쪽을 버린다.
    const W = m + 1;
    const L = new Uint32Array((n + 1) * W);
    for (let i = n - 1; i >= 0; i--) {
      for (let j = m - 1; j >= 0; j--) {
        L[i * W + j] = ma[i] === mb[j] ? L[(i + 1) * W + j + 1] + 1 : Math.max(L[(i + 1) * W + j], L[i * W + j + 1]);
      }
    }
    let i = 0;
    let j = 0;
    while (i < n && j < m) {
      if (ma[i] === mb[j]) {
        ctx(ma[i]);
        i++;
        j++;
      } else if (L[(i + 1) * W + j] >= L[i * W + j + 1]) {
        del(ma[i++]);
      } else {
        add(mb[j++]);
      }
    }
    while (i < n) del(ma[i++]);
    while (j < m) add(mb[j++]);
  }

  for (let k = 0; k < suf; k++) ctx(a[a.length - suf + k]);
  return out;
}

/** 바뀐 줄 앞뒤 `context`줄씩을 묶은 묶음들. 바뀐 곳이 없으면 빈 목록. */
export function hunks(ops: DiffLine[], context = 3): Hunk[] {
  const changed: number[] = [];
  ops.forEach((o, i) => {
    if (o.kind !== 'ctx') changed.push(i);
  });
  const out: Hunk[] = [];
  let k = 0;
  while (k < changed.length) {
    let first = Math.max(0, changed[k] - context);
    let last = Math.min(ops.length - 1, changed[k] + context);
    k++;
    // 다음 바뀜의 앞 문맥이 이 묶음의 뒤 문맥과 겹치거나 맞닿으면 한 묶음으로 잇는다.
    while (k < changed.length && changed[k] - context <= last + 1) {
      last = Math.min(ops.length - 1, changed[k] + context);
      k++;
    }
    const lines = ops.slice(first, last + 1);
    out.push({ header: headerOf(ops, first, lines), lines });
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

/** 묶음의 줄을 나란히 보기 짝으로 바꾼다. 삭제·추가 묶음은 줄 순서대로 짝짓고, 남는 쪽은 null이다. */
export function sideBySide(lines: DiffLine[]): { left: DiffLine | null; right: DiffLine | null }[] {
  const out: { left: DiffLine | null; right: DiffLine | null }[] = [];
  let i = 0;
  while (i < lines.length) {
    if (lines[i].kind === 'ctx') {
      out.push({ left: lines[i], right: lines[i] });
      i++;
      continue;
    }
    const dels: DiffLine[] = [];
    const adds: DiffLine[] = [];
    while (i < lines.length && lines[i].kind === 'del') dels.push(lines[i++]);
    while (i < lines.length && lines[i].kind === 'add') adds.push(lines[i++]);
    const rows = Math.max(dels.length, adds.length);
    for (let r = 0; r < rows; r++) out.push({ left: dels[r] ?? null, right: adds[r] ?? null });
  }
  return out;
}
