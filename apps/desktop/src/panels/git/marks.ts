import { containsPath, joinRef, parentRef, pathKey, samePath } from '../../core/ref';
// 파일 패널 줄의 git 표시(목업 01·04, VS Code 파일 탐색기와 같은 규칙). 고친 파일은 연노랑 M, 새 파일은 초록 U·A, 지운 파일은
// 빨강 D(이름 취소선), 충돌은 붉은 !. 폴더는 안의 변경 가운데 가장 눈에 띄는 색으로 이름만 칠한다(글자는 없다, 지운 것은
// 폴더로 올리지 않는다). 뿌리의 브랜치 이름도 여기서 준다. 상태는 Git 패널과 같은 폴더별 상태(model.ts)를 읽는다.
import { createMemo, createRoot, createSignal, type Accessor } from 'solid-js';
import type { Change, GitStatus } from './api';
import { handleFor, type GitHandle } from './model';
import { acquireWatch, needsWorkTree } from './watcher';

export type MarkClass = 'm' | 'u' | 'd' | 'x';
export interface GitMark {
  cls: MarkClass;
  /** 파일의 상태 글자. 폴더는 null. */
  letter: string | null;
}

const PRIORITY: Record<MarkClass, number> = { x: 4, m: 3, u: 2, d: 1 };

export function classOf(status: Change['status']): MarkClass {
  switch (status) {
    case '!':
      return 'x';
    case 'D':
      return 'd';
    case 'A':
    case 'U':
      return 'u';
    default:
      return 'm';
  }
}

/**
 * git이 준 저장소 맨 위 기준 경로를, 파일 패널이 쥔 뿌리 폴더 아래의 절대 경로로 바꾼다. 뿌리 밖이면 null.
 * `prefix`는 git이 잰 뿌리 폴더의 저장소 안 위치(`pkg/`, 맨 위면 빈 글자)다 — 뿌리가 링크 경로여도 실제 위치로 맞춘다.
 */
export function absOf(root: string, prefix: string, rel: string): string | null {
  if (!prefix) return joinRef(root, rel);
  return rel.startsWith(prefix) ? joinRef(root, rel.slice(prefix.length)) : null;
}

/** 상태에서 절대 경로 → 표시를 만든다. 한 파일에 스테이징된 변경과 안 된 변경이 같이 있으면 더 눈에 띄는 쪽이다. */
export function buildMarks(root: string, status: GitStatus): Map<string, GitMark> {
  const out = new Map<string, GitMark>();
  const put = (path: string, cls: MarkClass, letter: string | null) => {
    const key = pathKey(path);
    const cur = out.get(key);
    if (!cur || PRIORITY[cls] > PRIORITY[cur.cls]) out.set(key, { cls, letter });
  };
  for (const c of [...status.staged, ...status.changes]) {
    const abs = absOf(root, status.prefix, c.path);
    if (!abs) continue;
    const cls = classOf(c.status);
    put(abs, cls, c.status);
    if (cls === 'd') continue;
    for (let dir = parentRef(abs); dir !== null && !samePath(dir, root); dir = parentRef(dir)) {
      put(dir, cls, null);
    }
  }
  return out;
}

/** 무시된 경로(절대 경로): 파일 집합과 폴더 목록(그 아래가 모두 무시). */
export interface Ignored {
  files: Set<string>;
  dirs: string[];
}

export function buildIgnored(root: string, status: GitStatus): Ignored {
  const files = new Set<string>();
  const dirs: string[] = [];
  for (const p of status.ignored) {
    // 변경 표시와 같이 상태를 읽은 폴더(root) 기준으로 바꾼다. 그 폴더 밖의 경로는 버린다.
    const abs = absOf(root, status.prefix, p.replace(/\/+$/, ''));
    if (!abs) continue;
    if (p.endsWith('/')) dirs.push(abs.replace(/\/+$/, ''));
    else files.add(pathKey(abs));
  }
  return { files, dirs };
}

export function ignoredIn(ig: Ignored, path: string): boolean {
  return ig.files.has(pathKey(path)) || ig.dirs.some((d) => containsPath(d, path));
}

const [tracked, setTracked] = createSignal<GitHandle[]>([]);
const marks = new WeakMap<GitHandle, Accessor<Map<string, GitMark>>>();
const ignores = new WeakMap<GitHandle, Accessor<Ignored>>();

function ignoresOf(h: GitHandle): Accessor<Ignored> {
  let m = ignores.get(h);
  if (!m) {
    m = createRoot(() => createMemo(() => (h.view.status ? buildIgnored(h.cwd, h.view.status) : { files: new Set<string>(), dirs: [] })));
    ignores.set(h, m);
  }
  return m;
}

function marksOf(h: GitHandle): Accessor<Map<string, GitMark>> {
  let m = marks.get(h);
  if (!m) {
    m = createRoot(() => createMemo(() => (h.view.status ? buildMarks(h.cwd, h.view.status) : new Map())));
    marks.set(h, m);
  }
  return m;
}

let active: GitHandle[] | null = null;

/**
 * 파일 패널이 보이는 뿌리들을 알린다. 그 폴더들의 git 상태를 읽고 저장소 감시를 잡는다(외부 스테이징·커밋·브랜치 변경이 줄에
 * 반영된다). 돌려받은 함수로 놓는다.
 */
export function trackRoots(workspacePath: string, roots: readonly string[]): () => void {
  const handles = roots.map((r) => handleFor(r, workspacePath));
  const releases = roots.map((r) => acquireWatch(r, needsWorkTree(r)));
  active = handles;
  setTracked(handles);
  return () => {
    for (const release of releases) release();
    if (active === handles) {
      active = null;
      setTracked([]);
    }
  };
}

/** 이 경로의 표시. 없으면 null. */
export function gitMark(path: string): GitMark | null {
  const key = pathKey(path);
  for (const h of tracked()) {
    const hit = marksOf(h)().get(key);
    if (hit) return hit;
  }
  return null;
}

/** git이 무시하는 경로인가(VS Code 탐색기처럼 흐리게 그린다). */
export function gitIgnored(path: string): boolean {
  return tracked().some((h) => ignoredIn(ignoresOf(h)(), path));
}

/** 이 뿌리의 브랜치 이름(분리된 HEAD면 짧은 해시). 저장소가 아니거나 아직 못 읽었으면 null. */
export function branchOf(root: string): string | null {
  const s = tracked().find((h) => samePath(h.cwd, root))?.view.status;
  if (!s) return null;
  return s.branch.head ?? s.branch.oid?.slice(0, 7) ?? null;
}
