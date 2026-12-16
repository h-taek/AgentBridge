// 파일 트리 하나(워크스페이스 또는 미리 보기 폴더마다 하나)의 상태와 동작. 패널 몸(Panel.tsx)과 아래 막대(Foot.tsx)가 함께 쓴다.
// 워크스페이스를 오가도 펼친 폴더가 남도록 경로마다 하나를 쥐고 있다.
import { batch, createSignal, type Accessor } from 'solid-js';
import { createStore, produce } from 'solid-js/store';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { t } from '../../i18n';
import { AppError } from '../../invoke';
import { toast } from '../../overlays';
import { copyText } from '../../shell/actions';
import { openFileTab, renameFileTabs, state } from '../../state/store';
import { fsCreate, fsList, fsRename, fsReveal, fsTrash, onFsChanges, type FsChanges } from './api';
import { addRoots, previewRoot, removeRoot, rootsOf } from './roots';
import { affected, forget, isUnder, parentOf, relativePath, type TreeData } from './tree';

export type Editing = { mode: 'rename'; path: string } | { mode: 'new'; dir: string; isDir: boolean };

export interface FileTree {
  readonly key: string;
  /** 미리 보기면 목록 읽기만 된다(편집·새 파일·Finder·열기 없음). */
  preview: Accessor<boolean>;
  roots: Accessor<string[]>;
  data: TreeData;
  errors: Record<string, string | undefined>;
  selected: Accessor<string | null>;
  /** 고른 줄. 폴더인지는 새 파일을 어디에 만들지 정하는 데 쓴다. */
  select(path: string | null, isDir?: boolean): void;
  editing: Accessor<Editing | null>;
  setEditing(e: Editing | null): void;
  toggle(path: string, chain?: readonly string[]): Promise<void>;
  expand(path: string): Promise<void>;
  collapse(paths: readonly string[]): void;
  load(dir: string): Promise<void>;
  /** 이 파일이 보이게 위 폴더를 펼치고 고른다. */
  reveal(path: string, isDir?: boolean): Promise<void>;
  onChanges(msg: FsChanges): void;
  rootOf(path: string): string | null;
  open(path: string): void;
  startNew(isDir: boolean, base?: { path: string; isDir: boolean } | null): Promise<void>;
  commitNew(name: string): Promise<void>;
  commitRename(from: string, name: string, isDir: boolean): Promise<void>;
  trash(path: string): Promise<void>;
  revealInFinder(path: string): Promise<void>;
  copyPath(path: string): Promise<void>;
  copyRelativePath(path: string): Promise<void>;
  addRootsFromDialog(): Promise<void>;
  removeRoot(root: string): Promise<void>;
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

function create(key: string): FileTree {
  const preview = () => previewRoot() === key && !state.workspaces.some((w) => w.path === key);
  const roots = () => (preview() ? [key] : rootsOf(key));
  const [data, setData] = createStore<TreeData>({ children: {}, expanded: { [key]: true } });
  const [errors, setErrors] = createStore<Record<string, string | undefined>>({});
  const [selection, setSelection] = createSignal<{ path: string; isDir: boolean } | null>(null);
  const selected = () => selection()?.path ?? null;
  const select = (path: string | null, isDir = false) => setSelection(path === null ? null : { path, isDir });
  const [editing, setEditing] = createSignal<Editing | null>(null);
  const loading = new Map<string, Promise<void>>();

  const load = (dir: string): Promise<void> => {
    const running = loading.get(dir);
    if (running) return running;
    const job = fsList(dir)
      .then(
        (list) =>
          batch(() => {
            setData('children', dir, list);
            setErrors(dir, undefined);
          }),
        (e: unknown) => setErrors(dir, e instanceof Error ? e.message : String(e)),
      )
      .finally(() => loading.delete(dir));
    loading.set(dir, job);
    return job;
  };

  /** 펼친다. 하위 항목이 폴더 하나뿐이면 그 폴더도 펼친다(한 줄로 합쳐 보인다). */
  const expand = async (path: string): Promise<void> => {
    setData('expanded', path, true);
    if (!data.children[path]) await load(path);
    const kids = data.children[path];
    if (kids?.length === 1 && kids[0].isDir && !kids[0].isSymlink) await expand(kids[0].path);
  };

  const collapse = (paths: readonly string[]) =>
    setData(
      produce((d) => {
        for (const p of paths) delete d.expanded[p];
      }),
    );

  const rootOf = (path: string) =>
    roots()
      .filter((r) => isUnder(path, r))
      .sort((a, b) => b.length - a.length)[0] ?? null;

  const tree: FileTree = {
    key,
    preview,
    roots,
    data,
    errors,
    selected,
    select,
    editing,
    setEditing,
    load,
    expand,
    collapse,
    rootOf,
    async toggle(path, chain = [path]) {
      if (data.expanded[path]) collapse(chain);
      else await expand(path);
    },
    async reveal(path, isDir = false) {
      const root = rootOf(path);
      if (!root) return;
      const dirs: string[] = [];
      for (let d = parentOf(path); d !== root && isUnder(d, root); d = parentOf(d)) dirs.unshift(d);
      setData('expanded', root, true);
      if (!data.children[root]) await load(root);
      for (const d of dirs) {
        setData('expanded', d, true);
        if (!data.children[d]) await load(d);
      }
      select(path, isDir);
    },
    onChanges(msg) {
      const { reload, removed } = affected(data, msg);
      if (removed.length) {
        setData(produce((d) => forget(d, removed)));
        const sel = selected();
        if (sel && removed.some((r) => isUnder(sel, r))) select(null);
      }
      for (const dir of reload) void load(dir);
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
      if (!rootOf(dir)) dir = roots()[0];
      await expand(dir);
      setEditing({ mode: 'new', dir, isDir });
    },
    async commitNew(raw) {
      const e = editing();
      setEditing(null);
      if (!e || e.mode !== 'new') return;
      const name = cleanName(raw);
      if (name === null) return;
      const path = `${e.dir}/${name}`;
      try {
        await fsCreate(path, e.isDir);
      } catch (err) {
        return fail(err, name);
      }
      await load(e.dir);
      await tree.reveal(path, e.isDir);
      if (!e.isDir) tree.open(path);
    },
    async commitRename(from, raw, isDir) {
      setEditing(null);
      const name = cleanName(raw);
      const parent = parentOf(from);
      if (name === null || `${parent}/${name}` === from) return;
      const to = `${parent}/${name}`;
      try {
        await fsRename(from, to);
      } catch (err) {
        return fail(err, name);
      }
      renameFileTabs(from, to);
      setData(produce((d) => forget(d, [from])));
      await load(parent);
      await tree.reveal(to, isDir);
    },
    async trash(path) {
      if (preview()) return;
      try {
        await fsTrash(path);
      } catch (err) {
        return fail(err);
      }
      setData(produce((d) => forget(d, [path])));
      if (selected() && isUnder(selected()!, path)) select(null);
      await load(parentOf(path));
    },
    async revealInFinder(path) {
      try {
        await fsReveal(path);
      } catch (err) {
        fail(err);
      }
    },
    copyPath: (path) => copyText(path),
    async copyRelativePath(path) {
      const root = rootOf(path);
      await copyText(root ? relativePath(path, root, roots().length) : path);
    },
    async addRootsFromDialog() {
      if (preview()) return;
      try {
        const picked = await openDialog({ directory: true, multiple: true, title: t('files.addRoots') });
        const paths = picked === null ? [] : Array.isArray(picked) ? picked : [picked];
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
  };
  // 패널이 닫혀 있어도 읽어 둔 목록이 디스크를 따라가게 늘 받는다.
  onFsChanges((m) => {
    if (m.workspacePath === key) tree.onChanges(m);
  });
  return tree;
}

const trees = new Map<string, FileTree>();

/** 그 경로(워크스페이스 또는 미리 보기 폴더)의 트리. */
export function treeFor(path: string): FileTree {
  let tree = trees.get(path);
  if (!tree) {
    tree = create(path);
    trees.set(path, tree);
  }
  return tree;
}
