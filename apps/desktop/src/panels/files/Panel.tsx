// 오른쪽 파일 패널의 몸(spec/02 6.1절 •7, 목업 01 .right .scroll). 작업 공간 뿌리마다 머리 줄(.rsec)과 그 아래 트리(모든 파일,
// 기본 제외 목록만 뺀다). 폴더 줄을 누르면 접고 펴고, 파일 줄을 누르면 편집기 탭으로 연다. 우클릭 메뉴는 목업 11 rc-file,
// 뿌리 머리 줄은 rc-root다. 이름 바꾸기·새 파일 이름은 줄 안 입력 칸에서 받는다. 활성 편집기 파일을 따라 그 줄을 고른다.
// 줄의 git 표시(이름 색·M/U 글자)는 D6이 `data-git`과 `.g` 자리에 붙인다.
import { For, Match, Show, Switch, createEffect, createMemo, createSignal, on, onMount, untrack } from 'solid-js';
import { homeDir } from '@tauri-apps/api/path';
import { t } from '../../i18n';
import { openMenu, type MenuItem } from '../../overlays';
import { state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { Icon } from '../../ui/icons';
import { treeFor, type FileTree } from './controller';
import { INDENT, flatten, parentOf, tildeParent, type EntryRow, type RootRow } from './tree';
import './files.css';

type View =
  | { key: string; type: 'root'; row: RootRow }
  | { key: string; type: 'entry'; row: EntryRow }
  | { key: string; type: 'new'; depth: number; isDir: boolean }
  | { key: string; type: 'error'; depth: number; text: string };

const [home, setHome] = createSignal<string | null>(null);
let homeAsked = false;

export function FilesBody(props: { workspacePath: string; cwd: string }) {
  return (
    <Show when={treeFor(props.workspacePath)} keyed>
      {(tree) => <Tree tree={tree} />}
    </Show>
  );
}

function activeEditorPath(key: string): string | null {
  if (state.center !== 'tabs' || state.focusPath !== key) return null;
  const w = state.workspaces.find((x) => x.path === key);
  const g = w?.groups[w.focusGroupId];
  const tab = g?.tabs.find((x) => x.id === g.activeTabId);
  const path = tab?.kind === 'editor' ? (tab.data as { path?: unknown }).path : null;
  return typeof path === 'string' ? path : null;
}

function views(tree: FileTree): View[] {
  const out: View[] = [];
  const editing = tree.editing();
  const pushNew = (depth: number) => {
    if (editing?.mode === 'new') out.push({ key: 'new', type: 'new', depth, isDir: editing.isDir });
  };
  for (const row of flatten(tree.data, tree.roots())) {
    if (row.kind === 'root') {
      out.push({ key: `r:${row.path}`, type: 'root', row });
      if (row.open && editing?.mode === 'new' && editing.dir === row.path) pushNew(1);
      const err = row.open ? tree.errors[row.path] : undefined;
      if (err) out.push({ key: `x:${row.path}`, type: 'error', depth: 1, text: err });
      continue;
    }
    out.push({ key: `e:${row.root}\0${row.path}`, type: 'entry', row });
    if (row.open && editing?.mode === 'new' && editing.dir === row.path) pushNew(row.depth + 1);
    const err = row.open ? tree.errors[row.path] : undefined;
    if (err) out.push({ key: `x:${row.root}\0${row.path}`, type: 'error', depth: row.depth + 1, text: err });
  }
  return out;
}

function Tree(props: { tree: FileTree }) {
  // 트리가 바뀌면 FilesBody가 이 컴포넌트를 새로 만든다(keyed). 그래서 한 번만 읽는다.
  const tree = untrack(() => props.tree);
  let el!: HTMLDivElement;
  const all = createMemo(() => views(tree));
  const byKey = createMemo(() => new Map(all().map((v) => [v.key, v])));
  const keys = createMemo(() => all().map((v) => v.key));

  // 펼친 뿌리를 아직 읽지 않았으면 읽는다(새로 더한 뿌리·처음 연 패널).
  createEffect(() => {
    for (const r of tree.roots()) {
      if (tree.data.expanded[r] && !tree.data.children[r] && !tree.errors[r]) void tree.load(r);
    }
  });
  // 활성 편집기 파일을 따라 고른다(VS Code `explorer.autoReveal`).
  createEffect(
    on(
      () => activeEditorPath(tree.key),
      (p) => {
        if (p && tree.rootOf(p)) void tree.reveal(p);
      },
    ),
  );
  onMount(() => {
    if (homeAsked) return;
    homeAsked = true;
    homeDir().then(setHome, () => undefined);
  });

  const entries = () => all().filter((v): v is Extract<View, { type: 'entry' | 'root' }> => v.type === 'entry' || v.type === 'root');
  const current = () => entries().find((v) => v.row.path === tree.selected());

  const selectView = (v: Extract<View, { type: 'entry' | 'root' }>) =>
    tree.select(v.row.path, v.type === 'root' || v.row.isDir);

  const fileMenu = async (row: EntryRow, e: MouseEvent) => {
    e.preventDefault();
    tree.select(row.path, row.isDir);
    const ro = tree.preview();
    const items: MenuItem[] = [
      { id: 'newFile', label: t('files.newFile'), disabled: ro },
      { id: 'newFolder', label: t('files.newFolder'), disabled: ro },
      { id: 'reveal', label: t('files.reveal'), keybinding: '⌥⌘R', disabled: ro },
      { separator: true },
      { id: 'copyPath', label: t('files.copyPath'), keybinding: '⌥⌘C' },
      { id: 'copyRelativePath', label: t('files.copyRelativePath'), keybinding: '⇧⌥⌘C' },
      { separator: true },
      { id: 'rename', label: t('files.rename'), keybinding: '↵', disabled: ro },
      { id: 'delete', label: t('files.delete'), keybinding: '⌘⌫', disabled: ro },
    ];
    const picked = await openMenu(new DOMRect(e.clientX, e.clientY, 0, 0), items);
    await run(picked, row.path, row.isDir);
  };

  const rootMenu = async (row: RootRow, e: MouseEvent) => {
    e.preventDefault();
    tree.select(row.path, true);
    const ro = tree.preview();
    const picked = await openMenu(new DOMRect(e.clientX, e.clientY, 0, 0), [
      { id: 'reveal', label: t('files.reveal'), keybinding: '⌥⌘R', disabled: ro },
      { id: 'copyPath', label: t('files.copyPath'), keybinding: '⌥⌘C' },
      { separator: true },
      { id: 'removeRoot', label: t('files.removeRoot'), disabled: ro || row.path === tree.key },
    ]);
    if (picked === 'removeRoot') return tree.removeRoot(row.path);
    await run(picked, row.path, true);
  };

  const run = async (id: string | null, path: string, isDir: boolean) => {
    switch (id) {
      case 'newFile':
      case 'newFolder':
        return tree.startNew(id === 'newFolder', { path, isDir });
      case 'reveal':
        return tree.revealInFinder(path);
      case 'copyPath':
        return tree.copyPath(path);
      case 'copyRelativePath':
        return tree.copyRelativePath(path);
      case 'rename':
        if (!tree.roots().includes(path)) tree.setEditing({ mode: 'rename', path });
        return;
      case 'delete':
        if (!tree.roots().includes(path)) return tree.trash(path);
    }
  };

  const activate = (v: Extract<View, { type: 'entry' | 'root' }>) => {
    selectView(v);
    if (v.type === 'root') return void tree.toggle(v.row.path);
    if (v.row.isDir) return void tree.toggle(v.row.path, v.row.chain);
    tree.open(v.row.path);
  };

  // 트리에 초점이 있을 때의 키(VS Code 탐색기와 같음). 키 글자는 ⌥가 바꾸므로 물리 키(code)로 본다.
  const onKey = (e: KeyboardEvent) => {
    if (e.target !== el) return;
    const list = entries();
    const cur = current();
    const i = cur ? list.indexOf(cur) : -1;
    const meta = e.metaKey && !e.ctrlKey;
    const handled = () => {
      e.preventDefault();
      e.stopPropagation();
    };
    if (!e.metaKey && !e.altKey && !e.ctrlKey) {
      if (e.code === 'ArrowDown' || e.code === 'ArrowUp') {
        const next = list[Math.min(list.length - 1, Math.max(0, i + (e.code === 'ArrowDown' ? 1 : -1)))];
        if (next) selectView(next);
        return handled();
      }
      if (!cur) return;
      const open = cur.row.open;
      const dir = cur.type === 'root' || cur.row.isDir;
      if (e.code === 'ArrowRight') {
        if (dir && !open) void tree.toggle(cur.row.path);
        else if (dir && list[i + 1]) selectView(list[i + 1]);
        return handled();
      }
      if (e.code === 'ArrowLeft') {
        if (dir && open) tree.collapse(cur.type === 'entry' ? cur.row.chain : [cur.row.path]);
        else if (cur.type === 'entry') {
          const parent = parentOf(cur.row.chain[0]);
          const up = list.find((v) => v.row.path === parent);
          if (up) selectView(up);
        }
        return handled();
      }
      if (e.code === 'Enter' && cur.type === 'entry' && !tree.preview()) {
        tree.setEditing({ mode: 'rename', path: cur.row.path });
        return handled();
      }
      return;
    }
    if (!cur) return;
    if (meta && !e.altKey && !e.shiftKey && e.code === 'Backspace' && cur.type === 'entry') {
      void run('delete', cur.row.path, cur.row.isDir);
      return handled();
    }
    if (meta && !e.altKey && !e.shiftKey && e.code === 'ArrowDown') {
      activate(cur);
      return handled();
    }
    if (meta && e.altKey && !e.shiftKey && e.code === 'KeyR' && !tree.preview()) {
      void tree.revealInFinder(cur.row.path);
      return handled();
    }
    if (meta && e.altKey && e.code === 'KeyC') {
      void (e.shiftKey ? tree.copyRelativePath(cur.row.path) : tree.copyPath(cur.row.path));
      return handled();
    }
  };

  return (
    <div class="ftree" ref={el} tabindex={0} data-probe="files.tree" onKeyDown={onKey}>
      <For each={keys()}>
        {(key) => {
          const v = () => byKey().get(key);
          return (
            <Switch>
              <Match when={v()?.type === 'root' && (v() as Extract<View, { type: 'root' }>)}>
                {(rv) => (
                  <RootHeader
                    tree={tree}
                    row={rv().row}
                    onClick={() => {
                      el.focus();
                      activate(rv());
                    }}
                    onMenu={(e) => void rootMenu(rv().row, e)}
                  />
                )}
              </Match>
              <Match when={v()?.type === 'entry' && (v() as Extract<View, { type: 'entry' }>)}>
                {(ev) => (
                  <FileRow
                    tree={tree}
                    row={ev().row}
                    onClick={() => {
                      el.focus();
                      activate(ev());
                    }}
                    onMenu={(e) => void fileMenu(ev().row, e)}
                    onDone={() => el.focus()}
                  />
                )}
              </Match>
              <Match when={v()?.type === 'new' && (v() as Extract<View, { type: 'new' }>)}>
                {(nv) => (
                  <div class="fr" style={{ 'padding-left': `${10 + nv().depth * INDENT}px` }}>
                    <span class="tw" />
                    <Icon name={nv().isDir ? 'folder' : 'file'} size={15} />
                    <NameInput
                      value=""
                      onCommit={(name) => void tree.commitNew(name).then(() => el.focus())}
                      onCancel={() => {
                        tree.setEditing(null);
                        el.focus();
                      }}
                    />
                  </div>
                )}
              </Match>
              <Match when={v()?.type === 'error' && (v() as Extract<View, { type: 'error' }>)}>
                {(xv) => (
                  <div class="fr err" style={{ 'padding-left': `${10 + xv().depth * INDENT}px` }}>
                    <span class="tw" />
                    <span class="nm">{xv().text}</span>
                  </div>
                )}
              </Match>
            </Switch>
          );
        }}
      </For>
    </div>
  );
}

function RootHeader(props: { tree: FileTree; row: RootRow; onClick: () => void; onMenu: (e: MouseEvent) => void }) {
  const name = () => props.row.path.slice(props.row.path.lastIndexOf('/') + 1) || props.row.path;
  const extra = () => props.row.path !== props.tree.key;
  return (
    <div
      class="rsec"
      classList={{ sel: props.tree.selected() === props.row.path }}
      data-probe="files.root"
      data-path={props.row.path}
      title={props.row.path}
      onClick={() => props.onClick()}
      onContextMenu={(e) => props.onMenu(e)}
    >
      <Chevron dir={props.row.open ? 'down' : 'right'} kind="toggle" />
      <span class="rn">{name()}</span>
      {/* 레포 뿌리의 브랜치 이름은 D6이 이 자리에 단다. 더한 뿌리는 부모 폴더를 흐리게 적는다. */}
      <span class="meta" data-slot={extra() ? undefined : 'git-branch'}>
        {extra() ? tildeParent(props.row.path, home()) : ''}
      </span>
    </div>
  );
}

function FileRow(props: {
  tree: FileTree;
  row: EntryRow;
  onClick: () => void;
  onMenu: (e: MouseEvent) => void;
  onDone: () => void;
}) {
  const sel = () => props.tree.selected() === props.row.path;
  const renaming = () => {
    const e = props.tree.editing();
    return e?.mode === 'rename' && e.path === props.row.path;
  };
  const name = () => props.row.path.slice(props.row.path.lastIndexOf('/') + 1);
  return (
    <div
      class="fr"
      classList={{ sel: sel() }}
      style={{ 'padding-left': `${10 + props.row.depth * INDENT}px` }}
      data-probe={sel() ? 'files.row.sel' : 'files.row'}
      data-path={props.row.path}
      onClick={() => props.onClick()}
      onContextMenu={(e) => props.onMenu(e)}
    >
      <span class="tw" data-probe="files.row.twist">
        <Show when={props.row.isDir}>
          <Chevron dir={props.row.open ? 'down' : 'right'} kind="toggle" />
        </Show>
      </span>
      <Icon name={props.row.isDir ? 'folder' : 'file'} size={15} />
      <Show
        when={renaming()}
        fallback={
          <span class="nm" title={props.row.path}>
            {props.row.label}
          </span>
        }
      >
        <NameInput
          value={name()}
          selectStem={!props.row.isDir}
          onCommit={(text) => void props.tree.commitRename(props.row.path, text, props.row.isDir).then(props.onDone)}
          onCancel={() => {
            props.tree.setEditing(null);
            props.onDone();
          }}
        />
      </Show>
      <span class="g" data-slot="git" />
      <For each={props.row.guides}>
        {(g) => <span class="ig" classList={{ in: g.inner }} style={{ left: `${g.left}px` }} />}
      </For>
    </div>
  );
}

/** 줄 안 이름 칸. ↵는 확정, Esc는 취소, 초점을 잃으면 확정한다(VS Code와 같음). 파일 이름은 확장자 앞까지 고른다. */
function NameInput(props: { value: string; selectStem?: boolean; onCommit: (v: string) => void; onCancel: () => void }) {
  let done = false;
  let input!: HTMLInputElement;
  const finish = (commit: boolean) => {
    if (done) return;
    done = true;
    if (commit) props.onCommit(input.value);
    else props.onCancel();
  };
  onMount(() => {
    input.focus();
    const dot = props.selectStem ? props.value.lastIndexOf('.') : -1;
    input.setSelectionRange(0, dot > 0 ? dot : props.value.length);
  });
  return (
    <input
      ref={input}
      class="fin"
      value={props.value}
      spellcheck={false}
      onClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.isComposing) return;
        if (e.key === 'Enter') finish(true);
        if (e.key === 'Escape') finish(false);
      }}
      onBlur={() => finish(true)}
    />
  );
}
