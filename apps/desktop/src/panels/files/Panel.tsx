// 오른쪽 파일 패널의 몸(spec/02 6.1절 •7, 목업 01 .right .scroll). 작업 공간 뿌리마다 머리 줄(.rsec)과 그 아래 트리(모든 파일,
// 기본 제외 목록만 뺀다). 폴더 줄을 누르면 접고 펴고, 파일 줄을 누르면 편집기 탭으로 연다. 우클릭 메뉴는 목업 11 rc-file,
// 뿌리 머리 줄은 rc-root다. 이름 바꾸기·새 파일 이름은 줄 안 입력 칸에서 받는다. 활성 편집기 파일을 따라 그 줄을 고른다.
// 큰 폴더를 위해 스크롤 영역에 걸친 줄만 그리고(위아래는 빈 칸으로 높이만 채운다), 고른 줄이 화면 밖이면 스크롤해 보인다.
// 줄의 git 표시(이름 색·M/U 글자)는 git/marks.ts가 주고, 뿌리 머리의 브랜치 이름도 거기서 온다.
import { For, Match, Show, Switch, createEffect, createMemo, createSignal, on, onCleanup, onMount, untrack } from 'solid-js';
import { homeDir } from '@tauri-apps/api/path';
import { t } from '../../i18n';
import { openMenu, type MenuItem } from '../../overlays';
import { state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { fileIconUrl } from './fileIcon';
import { branchOf, gitIgnored, gitMark, trackRoots } from '../git/marks';
import { treeFor, type FileTree } from './controller';
import { INDENT, flatten, parentOf, tildeParent, visibleRange, type EntryRow, type RootRow } from './tree';
import './files.css';

type View =
  | { key: string; type: 'root'; row: RootRow }
  | { key: string; type: 'entry'; row: EntryRow }
  | { key: string; type: 'new'; depth: number; isDir: boolean }
  | { key: string; type: 'error'; depth: number; text: string };

/** 줄 높이(files.css): 뿌리 머리 줄 26px + 위 여백 4px, 나머지 24px. */
const ROOT_ROW = 30;
const ROW = 24;
/** 화면 위아래로 더 그려 두는 높이. */
const OVERSCAN = 240;

const heightOf = (v: View) => (v.type === 'root' ? ROOT_ROW : ROW);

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
  const keep = editing?.mode === 'rename' ? editing.path : editing?.mode === 'new' ? editing.dir : null;
  for (const row of flatten(tree.data, tree.roots(), keep, editing?.mode === 'new')) {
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
  const heights = createMemo(() => all().map(heightOf));
  const [viewport, setViewport] = createSignal({ top: 0, height: 800 });
  const range = createMemo(() => {
    const { top, height } = viewport();
    return visibleRange(heights(), top - OVERSCAN, height + 2 * OVERSCAN);
  });
  /** 줄마다 위 끝 위치(마지막은 전체 높이). */
  const offsets = createMemo(() => {
    const out = [0];
    for (const h of heights()) out.push(out[out.length - 1] + h);
    return out;
  });
  const sum = (from: number, to: number) => offsets()[to] - offsets()[from];
  const indexOfPath = (path: string) =>
    all().findIndex((v) => (v.type === 'entry' || v.type === 'root') && v.row.path === path);
  /** 이름 칸이 있는 줄의 key. 이 줄은 그릴 범위와 상관없이 늘 하나로 따로 그린다(스크롤해도 입력 요소·초점이 남게). */
  const editKey = createMemo(() => {
    const e = tree.editing();
    if (!e) return null;
    if (e.mode === 'new') return byKey().has('new') ? 'new' : null;
    const i = indexOfPath(e.path);
    return i >= 0 ? all()[i].key : null;
  });
  const editIndex = () => all().findIndex((v) => v.key === editKey());
  /** 그릴 줄. 범위 안의 이름 칸 줄은 같은 높이의 빈 칸(`ph:`)으로 둔다. */
  const keys = createMemo(() => {
    const [start, end] = range();
    const edit = editKey();
    return all()
      .slice(start, end)
      .map((v) => (v.key === edit ? `ph:${v.key}` : v.key));
  });
  const scroller = () => el.parentElement;
  const syncViewport = () => {
    const sc = scroller();
    if (sc) setViewport({ top: sc.scrollTop, height: sc.clientHeight });
  };
  /** 줄 `i`가 스크롤 영역 밖이면 스크롤해 보인다. */
  const bring = (i: number) => {
    const sc = scroller();
    if (!sc || i < 0) return;
    const y = sum(0, i);
    const h = heights()[i];
    if (y < sc.scrollTop) sc.scrollTop = y;
    else if (y + h > sc.scrollTop + sc.clientHeight) sc.scrollTop = y + h - sc.clientHeight;
    syncViewport();
  };

  // 뿌리들의 git 상태를 읽어 줄에 표시한다(미리 보기 트리는 열린 워크스페이스가 아니라 건너뛴다).
  createEffect(() => {
    if (!tree.preview()) onCleanup(trackRoots(tree.key, tree.roots()));
  });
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
    // 미리 보기는 감시하지 않으므로 보일 때마다 펼친 폴더를 다시 읽는다.
    if (tree.preview()) tree.refresh();
    const sc = scroller();
    if (sc) {
      syncViewport();
      sc.addEventListener('scroll', syncViewport, { passive: true });
      const ro = new ResizeObserver(syncViewport);
      ro.observe(sc);
      onCleanup(() => {
        sc.removeEventListener('scroll', syncViewport);
        ro.disconnect();
      });
    }
    if (homeAsked) return;
    homeAsked = true;
    homeDir().then(setHome, () => undefined);
  });
  // 고른 줄이 화면 밖이면 스크롤해 보인다: 고를 때(키보드 이동·활성 편집기 따라가기), 고른 줄이 목록에 나타날 때(위 폴더를 다
  // 읽었을 때), 패널이 다시 붙을 때 — 보이지 않는 줄에 ⌘⌫ 같은 키가 걸리지 않게.
  const shownSelection = createMemo(() => {
    const sel = tree.selected();
    return sel !== null && indexOfPath(sel) >= 0 ? sel : null;
  });
  createEffect(
    on(shownSelection, (sel) => {
      if (sel !== null) bring(indexOfPath(sel));
    }),
  );
  // 이름 칸을 열면 그 줄을 화면에 데려온다.
  createEffect(
    on(editKey, (key) => {
      if (key !== null) bring(all().findIndex((v) => v.key === key));
    }),
  );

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
    const picked = await openMenu(new DOMRect(e.clientX, e.clientY, 0, 0), items, { probe: 'overlay.rc-file' });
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
    ], { probe: 'overlay.rc-root' });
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

  /** key의 줄 하나를 그린다. */
  const renderRow = (key: string) => {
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
              <img class="fi" src={fileIconUrl('', nv().isDir)} alt="" />
              <NameInput
                tree={tree}
                onCommit={() => void tree.commitNew().then(() => el.focus())}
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
  };

  return (
    <div class="ftree" ref={el} tabindex={0} data-probe="files.tree" onKeyDown={onKey}>
      <div style={{ height: `${sum(0, range()[0])}px` }} />
      <For each={keys()}>
        {(key) => (key.startsWith('ph:') ? <div style={{ height: `${ROW}px` }} /> : renderRow(key))}
      </For>
      <Show when={editKey()} keyed>
        {(key) => (
          <div class="fedit" style={{ top: `${sum(0, editIndex())}px` }}>
            {renderRow(key)}
          </div>
        )}
      </Show>
      <div style={{ height: `${sum(range()[1], heights().length)}px` }} />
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
      {/* 레포 뿌리는 브랜치 이름을, 더한 뿌리는 부모 폴더를 흐리게 적는다. */}
      <span class="meta" data-slot={extra() ? undefined : 'git-branch'}>
        {extra() ? tildeParent(props.row.path, home()) : props.tree.preview() ? '' : (branchOf(props.row.path) ?? '')}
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
  const git = () => (props.tree.preview() ? null : gitMark(props.row.path));
  // 변경 표시가 없는 줄만 무시 색으로 칠한다(VS Code와 같이 변경 색이 앞선다).
  const ignored = () => !props.tree.preview() && git() === null && gitIgnored(props.row.path);
  const renaming = () => {
    const e = props.tree.editing();
    return e?.mode === 'rename' && e.path === props.row.path;
  };
  return (
    <div
      class="fr"
      classList={{ sel: sel(), [`git-${git()?.cls}`]: git() !== null, 'git-ignored': ignored() }}
      style={{ 'padding-left': `${10 + props.row.depth * INDENT}px` }}
      data-probe={sel() ? 'files.row.sel' : 'files.row'}
      data-path={props.row.path}
      data-git={git()?.cls}
      onClick={() => props.onClick()}
      onContextMenu={(e) => props.onMenu(e)}
    >
      <span class="tw" data-probe="files.row.twist">
        <Show when={props.row.isDir}>
          <Chevron dir={props.row.open ? 'down' : 'right'} kind="toggle" />
        </Show>
      </span>
      <img class="fi" src={fileIconUrl(props.row.path.slice(props.row.path.lastIndexOf('/') + 1), props.row.isDir)} alt="" />
      <Show
        when={renaming()}
        fallback={
          <span class="nm" title={props.row.path}>
            {props.row.label}
          </span>
        }
      >
        <NameInput
          tree={props.tree}
          selectStem={!props.row.isDir}
          onCommit={() => void props.tree.commitRename(props.row.path, props.row.isDir).then(props.onDone)}
          onCancel={() => {
            props.tree.setEditing(null);
            props.onDone();
          }}
        />
      </Show>
      <span class={`g ${git()?.letter ? git()!.cls : ''}`} data-slot="git">
        {git()?.letter ?? ''}
      </span>
      <For each={props.row.guides}>
        {(g) => <span class="ig" classList={{ in: g.inner }} style={{ left: `${g.left}px` }} />}
      </For>
    </div>
  );
}

/**
 * 줄 안 이름 칸. ↵는 확정, Esc는 취소, 초점을 잃으면 확정한다(VS Code와 같음). 파일 이름은 확장자 앞까지 고른다. 글은 트리의
 * `draft`에 둔다 — 목록이 바뀌거나 스크롤로 줄이 다시 그려져도 남고, 줄이 화면에서 빠질 때 잃는 초점은 확정으로 보지 않는다.
 */
function NameInput(props: { tree: FileTree; selectStem?: boolean; onCommit: () => void; onCancel: () => void }) {
  let done = false;
  let input!: HTMLInputElement;
  const finish = (commit: boolean) => {
    if (done) return;
    done = true;
    if (commit) props.onCommit();
    else props.onCancel();
  };
  onMount(() => {
    input.focus();
    const value = input.value;
    const dot = props.selectStem ? value.lastIndexOf('.') : -1;
    input.setSelectionRange(0, dot > 0 ? dot : value.length);
  });
  onCleanup(() => {
    done = true;
  });
  return (
    <input
      ref={input}
      class="fin"
      value={untrack(() => props.tree.draft())}
      spellcheck={false}
      onClick={(e) => e.stopPropagation()}
      onInput={(e) => props.tree.setDraft(e.currentTarget.value)}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.isComposing) return;
        if (e.key === 'Enter') finish(true);
        if (e.key === 'Escape') finish(false);
      }}
      onBlur={() => queueMicrotask(() => input.isConnected && finish(true))}
    />
  );
}
