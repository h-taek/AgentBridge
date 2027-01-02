// 파일 트리 하나(워크스페이스 또는 미리 보기 폴더마다 하나)의 상태와 동작. 패널 몸(Panel.tsx)과 아래 막대(Foot.tsx)가 함께 쓴다.
// 워크스페이스를 오가도 펼친 폴더가 남도록 경로마다 하나를 쥐고 있다. 워크스페이스를 닫으면 감시 구독과 읽어 둔 목록을 버리고
// (펼친 상태는 남긴다) 다시 열면 펼친 폴더를 다시 읽는다. 새 세션 화면의 트리는 열린 워크스페이스여도 따로 둔 미리 보기
// 트리다(목록 읽기만, 감시하지 않으므로 보일 때마다 다시 읽는다).
import { batch, createEffect, createMemo, createRoot, createSignal, type Accessor } from 'solid-js';
import { createStore, produce } from 'solid-js/store';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { t } from '../../i18n';
import { AppError } from '../../invoke';
import { toast } from '../../overlays';
import { copyText } from '../../shell/actions';
import { joinRef, displayPath, nameOf, readRef, deviceOf, LOCAL, pathOf } from '../../core/ref';
import { openFileTab, renameFileTabs, state } from '../../state/store';
import { fsCreate, fsList, fsMove, fsRename, fsReveal, fsTrash, onFsChanges, type FsChanges } from './api';
import type { Section } from './layout';
import { addRoots, ensureLayoutFile, followMoves, removeRoot, rootsOf, sectionsOf } from './roots';
import {
  affected,
  compactChain,
  forget,
  isSectionKey,
  isUnder,
  parentOf,
  relativePath,
  rescanPlan,
  sectionKey,
  type TreeData,
} from './tree';

export type Editing = { mode: 'rename'; path: string } | { mode: 'new'; dir: string; isDir: boolean };

export interface FileTree {
  readonly key: string;
  /** 미리 보기면 목록 읽기만 된다(편집·새 파일·Finder·열기 없음). */
  preview: Accessor<boolean>;
  roots: Accessor<string[]>;
  sections: Accessor<readonly Section[]>;
  data: TreeData;
  errors: Record<string, string | undefined>;
  /** 커서 줄(마지막으로 누르거나 키로 옮긴 줄). 키 이동·새 파일 위치·스크롤이 이 줄을 기준으로 한다. */
  selected: Accessor<string | null>;
  /** 그 줄 하나만 고른다(커서·범위 기준도 그 줄). 폴더인지는 새 파일을 어디에 만들지 정하는 데 쓴다. */
  select(path: string | null, isDir?: boolean): void;
  /** 고른 줄인가(여러 줄 선택). */
  isPicked(path: string): boolean;
  /** 고른 줄 전부(고른 순서). */
  picked: Accessor<readonly string[]>;
  /** ⌘클릭: 그 줄을 선택에 넣거나 뺀다. 커서·범위 기준은 그 줄이 된다. */
  togglePick(path: string, isDir: boolean): void;
  /** ⇧클릭·⇧↑↓: 범위 기준 줄은 그대로 두고 `paths`(화면 순서의 범위)를 고른다. 커서는 `path`로 간다. */
  pickRange(paths: readonly string[], path: string, isDir: boolean): void;
  /** 범위 기준 줄(⇧클릭의 시작). */
  anchor(): string | null;
  editing: Accessor<Editing | null>;
  /** 이름 칸을 연다. 칸의 글은 `draft`에 따로 둔다(목록이 바뀌어 줄이 다시 그려져도 남는다). */
  setEditing(e: Editing | null): void;
  draft: Accessor<string>;
  setDraft(text: string): void;
  toggle(path: string, chain?: readonly string[]): Promise<void>;
  expand(path: string): Promise<void>;
  collapse(paths: readonly string[]): void;
  /** `fresh`: 읽는 중인 것을 기다리지 않고 새로 읽는다(디스크가 바뀐 뒤). */
  load(dir: string, fresh?: boolean): Promise<void>;
  /** 디스크에 다시 맞춘다: `dirs`(없으면 뿌리 전부) 아래 펼친 폴더는 다시 읽고 접힌 폴더의 목록은 버린다. */
  refresh(dirs?: readonly string[]): void;
  /** 이 파일이 보이게 위 폴더를 펼치고 고른다. 나중에 부른 것만 고른다. */
  reveal(path: string, isDir?: boolean): Promise<void>;
  onChanges(msg: FsChanges): void;
  rootOf(path: string): string | null;
  open(path: string): void;
  startNew(isDir: boolean, base?: { path: string; isDir: boolean } | null): Promise<void>;
  /** 이름 칸의 글(`draft`)로 만든다. */
  commitNew(): Promise<void>;
  /** 이름 칸의 글(`draft`)로 바꾼다. */
  commitRename(from: string, isDir: boolean): Promise<void>;
  /** 그 폴더에 놓으면 실제로 옮길 항목들. 뿌리, 이미 그 폴더에 있는 것, 자기 안으로 가는 폴더, 다른 기기의 것은 뺀다. */
  movable(paths: readonly string[], dir: string): string[];
  /** 항목들을 폴더로 옮긴다. 이름이 겹쳐 거절되면 그 오류를 그대로 던진다(부른 쪽이 묻고 `replace`로 다시 부른다). */
  moveInto(paths: readonly string[], dir: string, replace: boolean): Promise<void>;
  trash(path: string): Promise<void>;
  /** 여러 항목을 휴지통으로 옮긴다. 뿌리와, 함께 고른 폴더 안의 항목은 건너뛴다. */
  trashMany(paths: readonly string[]): Promise<void>;
  revealInFinder(path: string): Promise<void>;
  /** 경로 여럿은 줄바꿈으로 잇는다(VS Code). */
  copyPath(paths: string | readonly string[]): Promise<void>;
  copyRelativePath(paths: string | readonly string[]): Promise<void>;
  addRootsFromDialog(): Promise<void>;
  removeRoot(root: string): Promise<void>;
  /** 작업 공간 구성 파일을 편집기 탭으로 연다. 없으면 만든다. */
  openLayout(): Promise<void>;
}

function message(e: unknown, name: string): string {
  if (e instanceof AppError && e.kind === 'invalid' && (e.data as { reason?: string } | undefined)?.reason === 'exists') {
    return t('files.exists', [name]);
  }
  return t('files.failed', [e instanceof Error ? e.message : String(e)]);
}

function fail(e: unknown, name = ''): void {
  void toast({ kind: 'error', message: message(e, name) });
}

/** 이름 칸의 글: 앞뒤 빈칸을 떼고, 비었거나 `.`·`..` 마디가 있으면 null. */
export function cleanName(raw: string): string | null {
  const name = raw.trim().replace(/^\/+|\/+$/g, '');
  if (!name || name.includes('\0') || name.split('/').some((p) => p === '' || p === '.' || p === '..')) return null;
  return name;
}

interface Owned extends FileTree {
  /** 감시 알림을 받기 시작한다. 닫혀 있다가 다시 붙으면 펼친 폴더를 다시 읽는다. */
  attach(): void;
  /** 감시 알림을 끊고 읽어 둔 목록을 버린다(펼친 상태는 남긴다). */
  detach(): void;
}

function create(key: string, isPreview: boolean): Owned {
  const preview = () => isPreview;
  const roots = () => (isPreview ? [key] : rootsOf(key));
  const sections = () => (isPreview ? [] : sectionsOf(key));
  /** 그 경로 자신이나 그것을 품은 폴더를 넣은 섹션의 자리와 항목. 여럿이면 가장 안쪽 항목이다. */
  const placeIn = (path: string) => {
    let hit: { section: number; item: string } | null = null;
    sections().forEach((s, section) => {
      for (const item of s.items) if (isUnder(path, item) && (!hit || item.length > hit.item.length)) hit = { section, item };
    });
    return hit as { section: number; item: string } | null;
  };
  const [data, setData] = createStore<TreeData>({ children: {}, expanded: { [key]: true } });
  const [errors, setErrors] = createStore<Record<string, string | undefined>>({});
  const [selection, setSelection] = createSignal<{ path: string; isDir: boolean } | null>(null);
  const selected = () => selection()?.path ?? null;
  const [picked, setPicked] = createSignal<readonly string[]>([]);
  // 트리는 패널의 반응 계산 안에서 처음 만들어질 수 있다. 그 계산이 다시 돌 때 함께 버려지지 않게 자기 뿌리에 둔다.
  const pickedSet = createRoot(() => createMemo(() => new Set(picked())));
  let anchor: string | null = null;
  const select = (path: string | null, isDir = false) =>
    batch(() => {
      setSelection(path === null ? null : { path, isDir });
      setPicked(path === null ? [] : [path]);
      anchor = path;
    });
  /** 사라진 경로(와 그 아래)를 선택에서 뺀다. */
  const unpick = (gone: readonly string[]) => {
    const keep = picked().filter((p) => !gone.some((g) => isUnder(p, g)));
    if (keep.length !== picked().length) setPicked(keep);
    if (anchor !== null && gone.some((g) => isUnder(anchor!, g))) anchor = null;
    const sel = selected();
    if (sel && gone.some((g) => isUnder(sel, g))) setSelection(null);
  };
  // 합친 줄은 접으면 바깥 폴더를, 펼치면 맨 안쪽 폴더를 가리킨다. 고른 것이 그 줄을 따라간다.
  const follow = (from: readonly string[], to: string) =>
    batch(() => {
      const swap = (p: string) => (from.includes(p) ? to : p);
      setPicked([...new Set(picked().map(swap))]);
      const sel = selection();
      if (sel) setSelection({ path: swap(sel.path), isDir: sel.isDir });
      if (anchor !== null) anchor = swap(anchor);
    });
  const isExpanded = (path: string) => !!data.expanded[path];
  /** 펼친 폴더를 골라 두었으면 그 폴더가 든 합친 줄을 고른 것으로 옮긴다. */
  const followOpen = (path: string) => {
    const entry = data.children[parentOf(path)]?.find((e) => e.path === path);
    // 뿌리 머리 줄은 합치지 않는다(프로젝트 안의 폴더를 뿌리로 더한 때).
    if (!entry || roots().includes(path)) return;
    const placed = new Set(sections().flatMap((s) => s.items));
    const chain = compactChain(data, entry, isExpanded, null, placed);
    follow([path], chain[chain.length - 1].path);
  };
  const [editing, setEditingSignal] = createSignal<Editing | null>(null);
  const [draft, setDraft] = createSignal('');
  const setEditing = (e: Editing | null) =>
    batch(() => {
      const prev = editing();
      setDraft(e?.mode === 'rename' ? nameOf(e.path) : '');
      setEditingSignal(e);
      // 새 항목 칸 때문에 제 줄이던 폴더가 다시 합쳐진다.
      if (!e && prev?.mode === 'new') followOpen(prev.dir);
    });
  const loading = new Map<string, Promise<void>>();
  let revealSeq = 0;
  let off: (() => void) | null = null;
  /** 트리 수명. 떼면(워크스페이스를 닫으면) 늘어 그 전에 나간 목록 읽기의 답을 버린다. */
  let life = 0;
  /** 폴더마다 마지막 목록 읽기 번호. 늦게 온 앞 읽기의 답이 나중 읽기의 답을 덮지 않게 한다. */
  const latest = new Map<string, number>();
  let asked = 0;

  /** 폴더 목록을 읽는다. `fresh`가 아니면 읽는 중인 것을 기다린다(바뀐 뒤 다시 읽을 때는 새로 묻는다). */
  const load = (dir: string, fresh = false): Promise<void> => {
    const running = loading.get(dir);
    if (running && !fresh) return running;
    const mine = ++asked;
    const born = life;
    latest.set(dir, mine);
    const current = () => born === life && latest.get(dir) === mine;
    const job = fsList(dir)
      .then(
        (list) => {
          if (!current()) return;
          batch(() => {
            setData('children', dir, list);
            setErrors(dir, undefined);
          });
        },
        (e: unknown) => {
          if (current()) setErrors(dir, e instanceof Error ? e.message : String(e));
        },
      )
      .finally(() => {
        if (loading.get(dir) === job) loading.delete(dir);
      });
    loading.set(dir, job);
    return job;
  };

  /** 사라졌거나 종류가 바뀐 경로 아래로 이미 나간 목록 읽기를 무효로 한다(늦게 와서 없어진 폴더의 목록을 다시 채우지 않게). */
  const invalidate = (paths: readonly string[]) => {
    for (const dir of latest.keys()) {
      if (paths.some((p) => isUnder(dir, p))) {
        latest.set(dir, ++asked);
        loading.delete(dir);
      }
    }
  };

  /** 펼친다. 하위 항목이 폴더 하나뿐이면 그 폴더도 펼친다(한 줄로 합쳐 보인다). */
  const expand = async (path: string): Promise<void> => {
    setData('expanded', path, true);
    if (!data.children[path]) await load(path);
    const kids = data.children[path];
    if (kids?.length === 1 && kids[0].isDir && !kids[0].isSymlink) await expand(kids[0].path);
  };

  /** `paths`: 접는 줄의 폴더들(바깥부터). */
  const collapse = (paths: readonly string[]) =>
    batch(() => {
      setData(
        produce((d) => {
          for (const p of paths) delete d.expanded[p];
        }),
      );
      follow(paths, paths[0]);
    });

  const rootOf = (path: string) =>
    roots()
      .filter((r) => isUnder(path, r))
      .sort((a, b) => b.length - a.length)[0] ?? null;

  /** 이름이나 자리가 바뀐 항목을 탭 · 읽어 둔 목록 · 구성 파일이 따라가게 한다. */
  const followed = async (moves: readonly { from: string; to: string }[]) => {
    for (const m of moves) renameFileTabs(m.from, m.to);
    const from = moves.map((m) => m.from);
    invalidate(from);
    setData(produce((d) => forget(d, from)));
    unpick(from);
    await followMoves(moves);
  };
  /** 함께 고른 폴더 안의 항목은 그 폴더와 함께 옮겨지므로 뺀다. */
  const tops = (paths: readonly string[]) => paths.filter((p) => !paths.some((q) => q !== p && isUnder(p, q)));

  const refresh = (dirs: readonly string[] = roots()) => {
    const { reload, drop } = rescanPlan(data, dirs);
    // 접힌 폴더는 목록을 버리고, 이미 나간 그 폴더의 목록 읽기도 무효로 한다(늦게 와서 옛 목록을 다시 채우지 않게).
    for (const dir of latest.keys()) {
      if (!data.expanded[dir] && dirs.some((d) => isUnder(dir, d))) {
        latest.set(dir, ++asked);
        loading.delete(dir);
      }
    }
    if (drop.length) {
      setData(
        produce((d) => {
          for (const k of drop) delete d.children[k];
        }),
      );
    }
    for (const dir of reload) void load(dir, true);
  };

  const tree: Owned = {
    key,
    preview,
    roots,
    sections,
    data,
    errors,
    selected,
    select,
    isPicked: (path) => pickedSet().has(path),
    picked,
    togglePick(path, isDir) {
      batch(() => {
        const cur = picked();
        setPicked(cur.includes(path) ? cur.filter((p) => p !== path) : [...cur, path]);
        setSelection({ path, isDir });
        anchor = path;
      });
    },
    pickRange(paths, path, isDir) {
      batch(() => {
        setPicked([...paths]);
        setSelection({ path, isDir });
      });
      anchor ??= path;
    },
    anchor: () => anchor,
    editing,
    setEditing,
    draft,
    setDraft,
    load,
    refresh,
    expand,
    collapse,
    rootOf,
    async toggle(path, chain = [path]) {
      if (isSectionKey(path)) return setData('expanded', path, data.expanded[path] === false);
      if (data.expanded[path]) return collapse(chain);
      await expand(path);
      followOpen(path);
    },
    async reveal(path, isDir = false) {
      const mine = ++revealSeq;
      // 섹션에 넣은 것은 원래 자리에 보이지 않으므로 섹션 쪽을 편다.
      const place = placeIn(path);
      const root = place?.item ?? rootOf(path);
      if (!root) return;
      const dirs: string[] = [];
      for (let d = parentOf(path); d !== root && isUnder(d, root); d = parentOf(d)) dirs.unshift(d);
      if (place) {
        setData('expanded', sectionKey(sections(), place.section), true);
        if (!data.children[parentOf(root)]) await load(parentOf(root));
      }
      if (!place || path !== root) {
        setData('expanded', root, true);
        if (!data.children[root]) await load(root);
      }
      for (const d of dirs) {
        setData('expanded', d, true);
        if (!data.children[d]) await load(d);
      }
      if (mine === revealSeq) select(path, isDir);
    },
    onChanges(msg) {
      const { reload, removed, replaced, rescan } = affected(data, msg);
      if (replaced.length) {
        invalidate(replaced);
        setData(produce((d) => forget(d, replaced)));
      }
      if (removed.length) {
        invalidate(removed);
        setData(produce((d) => forget(d, removed)));
        unpick(removed);
      }
      if (rescan.length) refresh(rescan);
      for (const dir of reload) void load(dir, true);
      // 섹션에 넣은 항목은 든 폴더의 목록으로 있는지 안다. 그 폴더가 새로 생기거나, 뿌리 밖이라 항목만 감시할 때 여기서 읽는다.
      for (const item of sections().flatMap((s) => s.items)) {
        const dir = parentOf(item);
        if (reload.has(dir)) continue;
        if (msg.changes.some((c) => c.kind !== 'modify' && (c.path === item || isUnder(dir, c.path)))) void load(dir, true);
      }
    },
    open(path) {
      if (preview()) return;
      openFileTab(path);
    },
    async startNew(isDir, base) {
      if (preview()) return;
      let dir = roots()[0];
      const pick = base ?? selection();
      if (pick) dir = pick.isDir ? pick.path : parentOf(pick.path);
      if (isSectionKey(dir) || (!rootOf(dir) && !placeIn(dir))) dir = roots()[0];
      await expand(dir);
      setEditing({ mode: 'new', dir, isDir });
    },
    async commitNew() {
      const e = editing();
      const raw = draft();
      setEditing(null);
      if (!e || e.mode !== 'new') return;
      const name = cleanName(raw);
      if (name === null) return;
      const path = joinRef(e.dir, name);
      try {
        await fsCreate(path, e.isDir);
      } catch (err) {
        return fail(err, name);
      }
      await load(e.dir, true);
      await tree.reveal(path, e.isDir);
      if (!e.isDir) tree.open(path);
    },
    async commitRename(from, isDir) {
      const raw = draft();
      setEditing(null);
      const name = cleanName(raw);
      const parent = parentOf(from);
      if (name === null) return;
      const to = joinRef(parent, name);
      if (to === from) return;
      try {
        await fsRename(from, to);
      } catch (err) {
        return fail(err, name);
      }
      await followed([{ from, to }]);
      await load(parent, true);
      await tree.reveal(to, isDir);
    },
    movable(paths, dir) {
      if (preview()) return [];
      const rs = roots();
      return tops(paths.filter((p) => !isSectionKey(p) && !rs.includes(p))).filter(
        (p) => parentOf(p) !== dir && !isUnder(dir, p) && deviceOf(p) === deviceOf(dir),
      );
    },
    async moveInto(paths, dir, replace) {
      const list = tree.movable(paths, dir);
      if (!list.length) return;
      const dirs = new Set(list.filter((p) => data.children[parentOf(p)]?.some((e) => e.path === p && e.isDir)));
      const { moved, failed } = await fsMove(list, dir, replace);
      await followed(moved);
      await Promise.all([...new Set([dir, ...moved.map((m) => parentOf(m.from))])].map((d) => load(d, true)));
      const last = moved.at(-1);
      if (last) {
        await tree.reveal(last.to, dirs.has(last.from));
        if (moved.length > 1) tree.pickRange(moved.map((m) => m.to), last.to, dirs.has(last.from));
      }
      if (failed) fail(new Error(failed));
    },
    async trash(path) {
      if (preview()) return;
      try {
        await fsTrash(path);
      } catch (err) {
        return fail(err);
      }
      invalidate([path]);
      setData(produce((d) => forget(d, [path])));
      unpick([path]);
      await load(parentOf(path), true);
    },
    async trashMany(paths) {
      if (preview()) return;
      const rs = roots();
      const done: string[] = [];
      for (const p of tops(paths.filter((p) => !isSectionKey(p) && !rs.includes(p)))) {
        try {
          await fsTrash(p);
          done.push(p);
        } catch (err) {
          fail(err);
        }
      }
      if (!done.length) return;
      invalidate(done);
      setData(produce((d) => forget(d, done)));
      unpick(done);
      await Promise.all([...new Set(done.map(parentOf))].map((dir) => load(dir, true)));
    },
    async revealInFinder(path) {
      if (deviceOf(path) !== LOCAL) return;
      try {
        await fsReveal(path);
      } catch (err) {
        fail(err);
      }
    },
    copyPath: (paths) => copyText((typeof paths === 'string' ? [paths] : paths).map((p) => displayPath(p)).join('\n')),
    async copyRelativePath(paths) {
      const rel = (path: string) => {
        const root = rootOf(path);
        return displayPath(path, root ? relativePath(path, root, roots().length) : pathOf(path));
      };
      await copyText(typeof paths === 'string' ? rel(paths) : paths.map(rel).join('\n'));
    },
    async addRootsFromDialog() {
      if (preview()) return;
      try {
        const picked = await openDialog({ directory: true, multiple: true, title: t('files.addRoots') });
        const paths = picked === null ? [] : (Array.isArray(picked) ? picked : [picked]).map(readRef);
        if (paths.length) await addRoots(key, paths);
      } catch (err) {
        fail(err);
      }
    },
    async removeRoot(root) {
      if (root === key) return;
      await removeRoot(key, root);
      setData(produce((d) => forget(d, [root])));
    },
    async openLayout() {
      if (preview()) return;
      const path = await ensureLayoutFile(key);
      if (path) openFileTab(path);
    },
    attach() {
      if (off) return;
      const reopened = Object.keys(data.expanded).length > 0 && Object.keys(data.children).length === 0;
      // 패널이 닫혀 있어도 읽어 둔 목록이 디스크를 따라가게 늘 받는다.
      off = onFsChanges((m) => {
        if (m.workspacePath === key) tree.onChanges(m);
      });
      if (reopened) refresh();
    },
    detach() {
      off?.();
      off = null;
      life += 1;
      loading.clear();
      latest.clear();
      batch(() => {
        setData(
          produce((d) => {
            d.children = {};
          }),
        );
        for (const k of Object.keys(errors)) setErrors(k, undefined);
        setEditing(null);
      });
    },
  };
  return tree;
}

const trees = new Map<string, Owned>();
const previews = new Map<string, Owned>();

/** 그 경로의 트리. 가운데가 새 세션 화면이면 그 폴더의 미리 보기 트리, 아니면 워크스페이스 트리다. */
export function treeFor(path: string): FileTree {
  const isPreview = state.center === 'new-session';
  const map = isPreview ? previews : trees;
  let tree = map.get(path);
  if (!tree) {
    tree = create(path, isPreview);
    map.set(path, tree);
    if (!isPreview) tree.attach();
  }
  return tree;
}

// 워크스페이스를 닫으면 그 트리를 떼고, 다시 열면 붙인다.
createRoot(() => {
  createEffect(() => {
    const open = new Set(state.workspaces.map((w) => w.path));
    for (const [key, tree] of trees) {
      if (open.has(key)) tree.attach();
      else tree.detach();
    }
  });
});
