import { path as paths } from '@ergane/ui/platform';
import { containsPath, nameOf, parentRef, pathOf, relativeTo, samePath } from '../../core/ref';
// 파일 트리의 순수 규칙: 줄 펼치기(정렬·한 줄로 합친 폴더·안내선), 감시 알림으로 다시 읽을 폴더 고르기, 보이는 줄 고르기.
// 정렬과 합치기는 VS Code 탐색기 기본값(폴더 먼저·자연 정렬·`explorer.compactFolders`)이다. 이름을 고치는 중인 폴더는 합치지
// 않고 제 줄로 둔다(VS Code도 합친 폴더 안에 새 파일을 만들 때 풀어 보인다).
import type { FsChanges, FsEntry } from './api';
import type { Section } from './layout';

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

/** 섹션의 머리 줄. `path`는 디스크의 경로가 아니라 줄을 가리키는 이름이다(`sectionKey`). */
export interface SectionRow {
  kind: 'section';
  path: string;
  name: string;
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
  /** 섹션에 바로 넣은 항목인가(이름 옆에 있는 곳을 적는다). */
  placed: boolean;
  /** 세로 안내선: 왼쪽 위치(px)와 맨 안쪽 열린 폴더의 선인지. */
  guides: { left: number; inner: boolean }[];
}

export type Row = RootRow | SectionRow | EntryRow;

/** 섹션 줄의 이름. 같은 이름의 섹션이 여럿이면 순번으로 가른다. 디스크 경로는 `/`나 `ssh://`로 시작해 겹치지 않는다. */
export const sectionKey = (sections: readonly { name: string }[], i: number): string =>
  `section:${sections.slice(0, i).filter((s) => s.name === sections[i].name).length}:${sections[i].name}`;
export const isSectionKey = (path: string): boolean => path.startsWith('section:');

export const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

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

/** 하위 항목이 폴더 하나뿐인 펼친 폴더를 이어 붙인다. 접힌 폴더는 목록을 읽어 두었어도 안의 이름을 잇지 않는다. 링크와
 * `keep`(고치는 중인 폴더) 뒤로는 잇지 않고, 섹션으로 뺀 항목(`placed`)은 잇지 않는다. */
export function compactChain(
  data: TreeData,
  entry: FsEntry,
  isOpen: (path: string) => boolean,
  keep: string | null = null,
  placed?: ReadonlySet<string>,
): FsEntry[] {
  const chain = [entry];
  for (;;) {
    const last = chain[chain.length - 1];
    if (!last.isDir || last.isSymlink || last.path === keep || !isOpen(last.path)) break;
    const kids = data.children[last.path];
    if (!kids || kids.length !== 1 || !kids[0].isDir || kids[0].isSymlink || placed?.has(kids[0].path)) break;
    chain.push(kids[0]);
  }
  return chain;
}

/** 줄 들여쓰기 한 단(VS Code 기본 들여쓰기 8px). */
export const INDENT = 8;
const GUIDE_BASE = 23;

/**
 * `keep`: 이름을 고치는 중인 항목이나 새 항목을 넣을 폴더 — 합친 줄에 묻히지 않고 제 줄이 되며, 위 폴더가 접혀 있어도 펼쳐
 * 보인다(입력 칸이 사라지지 않게). `keepOpen`이면 `keep` 자신도 펼친다(새 항목을 넣을 폴더).
 *
 * 차례는 프로젝트 폴더(첫 뿌리), 섹션, 더한 폴더다(spec/02 6.1절). 섹션에 넣은 항목은 원래 자리에서 빼고, 그것이 든 폴더의 목록에
 * 없으면(디스크에 없거나 아직 읽지 않음) 줄을 내지 않는다.
 */
export function flatten(
  data: TreeData,
  roots: readonly string[],
  keep: string | null = null,
  keepOpen = false,
  sections: readonly Section[] = [],
): Row[] {
  const placed = new Set(sections.flatMap((s) => s.items));
  const isOpen = (path: string) =>
    !!data.expanded[path] || (keep !== null && (keep === path ? keepOpen : isUnder(keep, path)));
  const sectionOpen = (s: Section, key: string) =>
    data.expanded[key] !== false || (keep !== null && s.items.some((i) => isUnder(keep, i)));
  const rows: Row[] = [];
  const entries: { row: EntryRow; ancestors: string[] }[] = [];
  const push = (e: FsEntry, root: string, depth: number, ancestors: string[], direct: boolean) => {
    const chain = compactChain(data, e, isOpen, keep, placed);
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
      placed: direct,
      guides: [],
    };
    rows.push(row);
    entries.push({ row, ancestors });
    if (open) walk(last.path, root, depth + 1, [...ancestors, last.path]);
  };
  const walk = (dir: string, root: string, depth: number, ancestors: string[]) => {
    for (const e of sortEntries(data.children[dir] ?? [])) {
      if (!placed.has(e.path)) push(e, root, depth, ancestors, false);
    }
  };
  const pushSection = (s: Section, i: number) => {
    const key = sectionKey(sections, i);
    const open = sectionOpen(s, key);
    rows.push({ kind: 'section', path: key, name: s.name, open });
    if (!open) return;
    for (const item of s.items) {
      const e = data.children[parentOf(item)]?.find((x) => x.path === item);
      if (e) push(e, item, 1, [], true);
    }
  };
  for (const [i, root] of roots.entries()) {
    if (i === 1) sections.forEach(pushSection);
    if (placed.has(root)) continue;
    const open = isOpen(root);
    rows.push({ kind: 'root', path: root, open });
    if (open) walk(root, root, 1, []);
  }
  if (roots.length < 2) sections.forEach(pushSection);
  // 안쪽에 열린 폴더가 보이는 폴더는 맨 안쪽이 아니다.
  const hasOpenInside = new Set<string>();
  for (const { row, ancestors } of entries) if (row.open) ancestors.forEach((a) => hasOpenInside.add(a));
  for (const { row, ancestors } of entries) {
    row.guides = ancestors.map((a, k) => ({ left: GUIDE_BASE + (k + 1) * INDENT, inner: !hasOpenInside.has(a) }));
  }
  return rows;
}

export function parentOf(path: string): string {
  return parentRef(path) ?? path;
}

export function isUnder(path: string, dir: string): boolean {
  return containsPath(dir, path);
}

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
  const rest = samePath(path, root) ? '' : relativeTo(root, path);
  if (rootCount <= 1) return rest;
  const name = nameOf(root) || pathOf(root);
  return rest ? paths.join(name, rest) : name;
}

/** `~`로 줄인 부모 폴더(더한 뿌리 머리 줄의 흐린 글자, 목업 01 `.rsec .meta`). */
export function tildeParent(path: string, home: string | null): string {
  const parent = parentOf(path);
  if (home && samePath(parent, home)) return home === '/' ? '~/' : '~';
  if (home && isUnder(parent, home)) return `~/${relativeTo(home, parent)}`;
  return parent;
}

/**
 * 섹션에 바로 넣은 항목 옆에 적는 있는 곳(spec/02 6.1절): 프로젝트 바로 아래면 없고, 프로젝트 안이면 부모의 상대 경로, 더한 폴더
 * 안이면 그 폴더 이름, 그 밖이면 부모 폴더다. 경로는 기기를 뗀 것이다.
 */
export function placeOf(path: string, roots: readonly string[], home: string | null): string {
  const [project, ...folders] = roots;
  const parent = parentOf(path);
  if (samePath(parent, project)) return '';
  if (isUnder(path, project)) return relativeTo(project, parent);
  const folder = folders.filter((f) => isUnder(parent, f)).sort((a, b) => b.length - a.length)[0];
  return folder ? nameOf(folder) : tildeParent(path, home);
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
