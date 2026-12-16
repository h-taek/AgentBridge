// 파일 트리의 순수 규칙: 줄 펼치기(정렬·한 줄로 합친 폴더·안내선)와 감시 알림으로 다시 읽을 폴더 고르기.
// 정렬과 합치기는 VS Code 탐색기 기본값(폴더 먼저·자연 정렬·`explorer.compactFolders`)이다.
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

export function sortEntries(list: readonly FsEntry[]): FsEntry[] {
  return [...list].sort((a, b) => Number(b.isDir) - Number(a.isDir) || collator.compare(a.name, b.name));
}

/** 하위 항목이 폴더 하나뿐인 폴더를 이어 붙인다(읽은 폴더까지만). 링크는 잇지 않는다. */
export function compactChain(data: TreeData, entry: FsEntry): FsEntry[] {
  const chain = [entry];
  for (;;) {
    const last = chain[chain.length - 1];
    if (!last.isDir || last.isSymlink) break;
    const kids = data.children[last.path];
    if (!kids || kids.length !== 1 || !kids[0].isDir || kids[0].isSymlink) break;
    chain.push(kids[0]);
  }
  return chain;
}

/** 줄 들여쓰기 한 단(목업 01 `.fr`의 `--d × 14px`). */
export const INDENT = 14;
const GUIDE_BASE = 19;

export function flatten(data: TreeData, roots: readonly string[]): Row[] {
  const rows: Row[] = [];
  const entries: { row: EntryRow; ancestors: string[] }[] = [];
  const walk = (dir: string, root: string, depth: number, ancestors: string[]) => {
    for (const e of sortEntries(data.children[dir] ?? [])) {
      const chain = compactChain(data, e);
      const last = chain[chain.length - 1];
      const open = last.isDir && !!data.expanded[last.path];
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
    const open = !!data.expanded[root];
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

/** 감시 알림에서 다시 읽을 폴더(읽어 둔 폴더만)와 지워진 폴더. */
export function affected(data: TreeData, msg: FsChanges): { reload: Set<string>; removed: string[] } {
  const reload = new Set<string>();
  const removed: string[] = [];
  for (const c of msg.changes) {
    const parent = parentOf(c.path);
    if (data.children[parent]) reload.add(parent);
    if (c.kind === 'remove') removed.push(c.path);
  }
  return { reload, removed };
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
