// 파일 트리의 순수 규칙: 줄 펼치기(정렬·한 줄로 합친 폴더·안내선), 감시 알림으로 다시 읽을 폴더 고르기, 보이는 줄 고르기.
// 정렬과 합치기는 VS Code 탐색기 기본값(폴더 먼저·자연 정렬·`explorer.compactFolders`)이다. 이름을 고치는 중인 폴더는 합치지
// 않고 제 줄로 둔다(VS Code도 합친 폴더 안에 새 파일을 만들 때 풀어 보인다).
import type { FsChanges, FsEntry } from './api';

export interface TreeData {
  /** 읽은 폴더 → 항목. 없으면 아직 읽지 않았다. */
  children: Record<string, FsEntry[] | undefined>;
  /** 펼친 폴더(뿌리 포함). */
  expanded: Record<string, boolean | undefined>;
}

export interface RootRow {
  kind: 'root';
  path: string;
  open: boolean;
}

export interface EntryRow {
  kind: 'entry';
  /** 줄이 가리키는 항목(합친 줄이면 맨 안쪽 폴더). */
  path: string;
  /** 합친 줄은 `crates/core/src`처럼 이름을 잇는다. */
  label: string;
  /** 합친 폴더 경로들(바깥부터). */
  chain: string[];
  isDir: boolean;
  isSymlink: boolean;
  /** 뿌리의 바로 아래가 1. */
  depth: number;
  open: boolean;
  root: string;
  /** 세로 안내선: 왼쪽 위치(px)와 맨 안쪽 열린 폴더의 선인지. */
  guides: { left: number; inner: boolean }[];
}

export type Row = RootRow | EntryRow;

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

/** 폴더별 정렬 결과. 목록을 다시 읽으면 배열이 바뀌어 새로 정렬한다. */
const sorted = new WeakMap<readonly FsEntry[], FsEntry[]>();

export function sortEntries(list: readonly FsEntry[]): FsEntry[] {
  let out = sorted.get(list);
  if (!out) {
    out = [...list].sort((a, b) => Number(b.isDir) - Number(a.isDir) || collator.compare(a.name, b.name));
    sorted.set(list, out);
  }
  return out;
}

/** 하위 항목이 폴더 하나뿐인 폴더를 이어 붙인다(읽은 폴더까지만). 링크와 `keep`(고치는 중인 폴더) 뒤로는 잇지 않는다. */
export function compactChain(data: TreeData, entry: FsEntry, keep: string | null = null): FsEntry[] {
  const chain = [entry];
  for (;;) {
    const last = chain[chain.length - 1];
    if (!last.isDir || last.isSymlink || last.path === keep) break;
    const kids = data.children[last.path];
    if (!kids || kids.length !== 1 || !kids[0].isDir || kids[0].isSymlink) break;
    chain.push(kids[0]);
  }
  return chain;
}

/** 줄 들여쓰기 한 단(목업 01 `.fr`의 `--d × 14px`). */
export const INDENT = 14;
const GUIDE_BASE = 19;

/**
 * `keep`: 이름을 고치는 중인 항목이나 새 항목을 넣을 폴더 — 합친 줄에 묻히지 않고 제 줄이 되며, 위 폴더가 접혀 있어도 펼쳐
 * 보인다(입력 칸이 사라지지 않게). `keepOpen`이면 `keep` 자신도 펼친다(새 항목을 넣을 폴더).
 */
export function flatten(
  data: TreeData,
  roots: readonly string[],
  keep: string | null = null,
  keepOpen = false,
): Row[] {
  const isOpen = (path: string) =>
    !!data.expanded[path] || (keep !== null && (keep === path ? keepOpen : isUnder(keep, path)));
  const rows: Row[] = [];
  const entries: { row: EntryRow; ancestors: string[] }[] = [];
  const walk = (dir: string, root: string, depth: number, ancestors: string[]) => {
    for (const e of sortEntries(data.children[dir] ?? [])) {
      const chain = compactChain(data, e, keep);
      const last = chain[chain.length - 1];
      const open = last.isDir && isOpen(last.path);
      const row: EntryRow = {
        kind: 'entry',
        path: last.path,
        label: chain.map((c) => c.name).join('/'),
        chain: chain.map((c) => c.path),
        isDir: last.isDir,
        isSymlink: last.isSymlink,
        depth,
        open,
        root,
        guides: [],
      };
      rows.push(row);
      entries.push({ row, ancestors });
      if (open) walk(last.path, root, depth + 1, [...ancestors, last.path]);
    }
  };
  for (const root of roots) {
    const open = isOpen(root);
    rows.push({ kind: 'root', path: root, open });
    if (open) walk(root, root, 1, []);
  }
  // 안쪽에 열린 폴더가 보이는 폴더는 맨 안쪽이 아니다.
  const hasOpenInside = new Set<string>();
  for (const { row, ancestors } of entries) if (row.open) ancestors.forEach((a) => hasOpenInside.add(a));
  for (const { row, ancestors } of entries) {
    row.guides = ancestors.map((a, k) => ({ left: GUIDE_BASE + (k + 1) * INDENT, inner: !hasOpenInside.has(a) }));
  }
  return rows;
}

export function parentOf(path: string): string {
  const i = path.lastIndexOf('/');
  return i <= 0 ? '/' : path.slice(0, i);
}

export function isUnder(path: string, dir: string): boolean {
  return path === dir || path.startsWith(dir.endsWith('/') ? dir : `${dir}/`);
}

const nameOf = (path: string) => path.slice(path.lastIndexOf('/') + 1);

/**
 * 감시 알림에서 다시 읽을 폴더, 지워진 항목, 다시 훑을 폴더. 목록이 바뀐 변경만 부모를 다시 읽는다: 내용만 바뀐 것(`modify`),
 * 이미 목록에 같은 종류로 있는 이름의 `create`(바꿔 넣는 저장), 목록에 없는 이름의 `remove`(임시 파일)는 다시 읽지 않는다.
 * 같은 이름이 다른 종류(파일↔폴더)로 들어온 `create`는 다시 읽고, 그 아래 읽어 둔 목록·펼침은 버린다(`replaced`).
 */
export function affected(
  data: TreeData,
  msg: FsChanges,
): { reload: Set<string>; removed: string[]; replaced: string[]; rescan: string[] } {
  const reload = new Set<string>();
  const removed: string[] = [];
  const replaced: string[] = [];
  const rescan: string[] = [];
  for (const c of msg.changes) {
    if (c.kind === 'rescan') {
      rescan.push(c.path);
      continue;
    }
    if (c.kind === 'modify') continue;
    const parent = parentOf(c.path);
    const list = data.children[parent];
    const entry = list?.find((e) => e.name === nameOf(c.path));
    if (c.kind === 'remove') {
      removed.push(c.path);
      if (entry) reload.add(parent);
    } else if (list && !entry) {
      reload.add(parent);
    } else if (entry && c.isDir !== undefined && c.isDir !== entry.isDir) {
      reload.add(parent);
      replaced.push(c.path);
    }
  }
  return { reload, removed, replaced, rescan };
}

/**
 * 다시 훑을 폴더 아래에서 펼친 폴더는 다시 읽고(읽어 둔 적이 없어도 — 다시 연 워크스페이스), 접힌 폴더의 읽어 둔 목록은
 * 버린다(펼칠 때 새로 읽는다).
 */
export function rescanPlan(data: TreeData, dirs: readonly string[]): { reload: string[]; drop: string[] } {
  const under = (key: string) => dirs.some((d) => isUnder(key, d));
  const reload = Object.keys(data.expanded).filter((k) => data.expanded[k] && under(k));
  const drop = Object.keys(data.children).filter((k) => !data.expanded[k] && under(k));
  return { reload, drop };
}

/** 지워진 폴더 아래의 읽은 목록과 펼침을 버린다. */
export function forget(data: TreeData, removed: readonly string[]): void {
  if (!removed.length) return;
  for (const key of Object.keys(data.children)) {
    if (removed.some((r) => isUnder(key, r))) delete data.children[key];
  }
  for (const key of Object.keys(data.expanded)) {
    if (removed.some((r) => isUnder(key, r))) delete data.expanded[key];
  }
}

/** 뿌리 기준 상대 경로. 뿌리가 여럿이면 VS Code처럼 뿌리 폴더 이름부터 적는다. */
export function relativePath(path: string, root: string, rootCount: number): string {
  const rest = path === root ? '' : path.slice(root.length + 1);
  if (rootCount <= 1) return rest;
  const name = root.slice(root.lastIndexOf('/') + 1);
  return rest ? `${name}/${rest}` : name;
}

/** `~`로 줄인 부모 폴더(더한 뿌리 머리 줄의 흐린 글자, 목업 01 `.rsec .meta`). */
export function tildeParent(path: string, home: string | null): string {
  const parent = parentOf(path);
  if (home && isUnder(parent, home)) return `~${parent.slice(home.replace(/\/$/, '').length)}`;
  return parent;
}

/** 줄 높이들과 스크롤 위치에서 화면에 걸친 줄의 범위 [처음, 끝). */
export function visibleRange(heights: readonly number[], top: number, height: number): [number, number] {
  let y = 0;
  let start = heights.length;
  let end = heights.length;
  for (let i = 0; i < heights.length; i++) {
    const next = y + heights[i];
    if (start === heights.length && next > top) start = i;
    if (y >= top + height) {
      end = i;
      break;
    }
    y = next;
  }
  return [Math.min(start, end), end];
}
