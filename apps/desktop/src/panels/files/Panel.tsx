import { fileKeyLabel, fileKeys, hasControlModifier, matches, primaryModifier } from '../../commands/registry';
// 오른쪽 파일 패널의 몸(spec/02 6.1절 •7, 목업 01 .right .scroll). 작업 공간 뿌리마다 머리 줄(.rsec)과 그 아래 트리(모든 파일,
// 기본 제외 목록만 뺀다). 폴더 줄을 누르면 접고 펴고, 파일 줄을 누르면 편집기 탭으로 연다. 우클릭 메뉴는 목업 11 rc-file,
// 뿌리 머리 줄은 rc-root다. 이름 바꾸기·새 파일 이름은 줄 안 입력 칸에서 받는다. 활성 편집기 파일을 따라 그 줄을 고른다.
// ⌘클릭·⇧클릭·⇧↑↓로 여러 줄을 고르고, 줄을 끌어 세션·터미널 탭에 놓으면 경로를 넣는다(spec/02 6.1절).
// 큰 폴더를 위해 스크롤 영역에 걸친 줄만 그리고(위아래는 빈 칸으로 높이만 채운다), 고른 줄이 화면 밖이면 스크롤해 보인다.
// 줄의 git 표시(이름 색·M/U 글자)는 git/marks.ts가 주고, 뿌리 머리의 브랜치 이름도 거기서 온다.
import { For, Match, Show, Switch, createEffect, createMemo, createSignal, on, onCleanup, onMount, untrack } from 'solid-js';
import { homeOf } from '../../core/home';
import { displayPath, nameOf, deviceOf, LOCAL, pathOf } from '../../core/ref';
import { t } from '../../i18n';
import { openMenu, type MenuItem } from '../../overlays';
import { state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { fileIconUrl } from './fileIcon';
import { branchOf, gitIgnored, gitMark, trackRoots } from '../git/marks';
import { beginFileDrag, cancelFileDrag, endFileDrag, moveFileDrag } from '../../shell/fileDrop';
import { treeFor, type FileTree } from './controller';
import { pickFile } from './pick';
import { INDENT, flatten, isSectionKey, isUnder, parentOf, placeOf, tildeParent, visibleRange, type EntryRow, type RootRow, type SectionRow } from './tree';
import './files.css';

type View =
  | { key: string; type: 'root'; row: RootRow }
  | { key: string; type: 'section'; row: SectionRow }
  | { key: string; type: 'entry'; row: EntryRow }
  | { key: string; type: 'new'; depth: number; isDir: boolean }
  | { key: string; type: 'error'; depth: number; text: string };

/** 줄 높이(files.css). 머리 줄과 파일 · 폴더 줄이 모두 같다. */
const ROW = 22;
/** 화면 위아래로 더 그려 두는 높이. */
const OVERSCAN = 240;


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
  for (const row of flatten(tree.data, tree.roots(), keep, editing?.mode === 'new', tree.sections())) {
    if (row.kind === 'section') {
      out.push({ key: `s:${row.path}`, type: 'section', row });
      continue;
    }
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
  const heights = createMemo(() => all().map(() => ROW));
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
    all().findIndex((v) => 'row' in v && v.row.path === path);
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
    if (tree.preview()) return;
    // 뿌리 밖에서 섹션에 넣은 항목은 그것이 든 저장소의 표시를 읽는다.
    const roots = tree.roots();
    const outside = tree.sections().flatMap((s) => s.items.filter((i) => !roots.some((r) => isUnder(i, r))));
    onCleanup(trackRoots(tree.key, [...new Set([...roots, ...outside.map(parentOf)])]));
  });
  // 펼친 뿌리를 아직 읽지 않았으면 읽는다(새로 더한 뿌리·처음 연 패널).
  createEffect(() => {
    for (const r of tree.roots()) {
      if (tree.data.expanded[r] && !tree.data.children[r] && !tree.errors[r]) void tree.load(r);
    }
  });
  // 섹션에 넣은 항목이 있는지는 그것이 든 폴더의 목록으로 안다.
  createEffect(() => {
    for (const dir of new Set(tree.sections().flatMap((s) => s.items.map(parentOf)))) {
      if (!tree.data.children[dir] && !tree.errors[dir]) void tree.load(dir);
    }
  });
  // 활성 편집기 파일을 따라 고른다(VS Code `explorer.autoReveal`).
  createEffect(
    on(
      () => activeEditorPath(tree.key),
      (p) => {
        if (p) void tree.reveal(p);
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

  type Line = Extract<View, { row: unknown }>;
  const entries = () => all().filter((v): v is Line => 'row' in v);
  const current = () => entries().find((v) => v.row.path === tree.selected());

  const isDirLine = (v: Line) => v.type !== 'entry' || v.row.isDir;
  const selectView = (v: Line) => tree.select(v.row.path, isDirLine(v));

  /** 고른 줄을 화면 순서로(접힌 폴더 안에 남은 것은 뒤에). */
  const pickedInOrder = () => {
    const set = new Set(tree.picked());
    const shown = entries()
      .filter((v) => set.has(v.row.path))
      .map((v) => v.row.path);
    return [...shown, ...tree.picked().filter((p) => !shown.includes(p))];
  };
  /** 메뉴·단축키가 걸 경로: 그 줄이 고른 줄 안이면 고른 줄 전부, 아니면 그 줄 하나(spec/02 6.1절). */
  const targets = (path: string) => (tree.isPicked(path) ? pickedInOrder() : [path]).filter((p) => !isSectionKey(p));
  /** 범위 기준 줄부터 `v`까지 고른다(⇧클릭·⇧↑↓). 기준 줄이 화면에 없으면 `v`만 고른다. */
  const rangeTo = (v: Line) => {
    const list = entries();
    const from = list.findIndex((x) => x.row.path === (tree.anchor() ?? tree.selected()));
    const to = list.indexOf(v);
    if (from < 0 || to < 0) return selectView(v);
    const [a, b] = from < to ? [from, to] : [to, from];
    tree.pickRange(
      list.slice(a, b + 1).map((x) => x.row.path),
      v.row.path,
      isDirLine(v),
    );
  };
  /** 줄 누르기: ⌘는 넣고 빼기, ⇧는 범위, 그냥 누르면 고르고 연다. 끌기로 끝난 누르기는 무시한다. */
  const click = (v: Line, e: MouseEvent) => {
    el.focus();
    if (dragged) return;
    if (primaryModifier(e)) return tree.togglePick(v.row.path, isDirLine(v));
    if (e.shiftKey) return rangeTo(v);
    activate(v, e.detail < 2);
  };

  // 줄 끌기(spec/02 6.1 · 6.3절 파일 끌어 놓기): 판정과 놓기는 Finder 끌기와 같은 shell/fileDrop.ts다. 탭 끌기(Stage.tsx)와 같은
  // 포인터 방식이다. Shift는 누르기 시작할 때가 아니라 끄는 도중에 보이면 된다(⇧클릭 범위 선택과 겹치지 않게 시작은 막지 않는다).
  let dragged = false;
  /** 마우스를 올린 줄. 끄는 동안에는 없다(놓을 폴더만 칠한다, spec/02 6.1절). */
  let over: Element | null = null;
  const light = (at: Element | null) => {
    const row = at && el.contains(at) ? at.closest('.fr, .rsec') : null;
    if (row === over) return;
    over?.classList.remove('over');
    row?.classList.add('over');
    over = row;
  };
  const startDrag = (v: Line, e: PointerEvent) => {
    dragged = false;
    if (e.button !== 0 || primaryModifier(e) || tree.editing() || v.type === 'section') return;
    const x0 = e.clientX;
    const y0 = e.clientY;
    let ghost: HTMLElement | null = null;
    let paths: string[] = [];
    let last = { x: x0, y: y0 };
    const move = (ev: PointerEvent) => {
      if (ev.buttons === 0) return finish(null);
      if (!ghost) {
        if (Math.hypot(ev.clientX - x0, ev.clientY - y0) < 5) return;
        paths = targets(v.row.path);
        beginFileDrag(
          'tree',
          paths,
          paths.map((p) => {
            const line = entries().find((x) => x.row.path === p);
            return line ? isDirLine(line) : false;
          }),
          ev.shiftKey,
          tree,
        );
        ghost = document.createElement('div');
        ghost.className = 'files-ghost';
        ghost.textContent = paths.length > 1 ? t('files.dragCount', [paths.length]) : nameOf(paths[0]);
        document.body.append(ghost);
        light(null);
        dragged = true;
      }
      ghost.style.transform = `translate(${ev.clientX + 10}px, ${ev.clientY + 8}px)`;
      last = { x: ev.clientX, y: ev.clientY };
      moveFileDrag(ev.clientX, ev.clientY, ev.shiftKey);
    };
    const finish = (at: { x: number; y: number; shift: boolean } | null) => {
      window.removeEventListener('pointermove', move, true);
      window.removeEventListener('pointerup', up, true);
      window.removeEventListener('pointercancel', cancel, true);
      window.removeEventListener('keydown', key, true);
      window.removeEventListener('blur', cancel);
      if (!ghost) return;
      ghost.remove();
      ghost = null;
      // 끌기를 끝낸 바로 그 클릭(같은 줄 위에서 놓았을 때)만 무시한다.
      setTimeout(() => (dragged = false));
      if (at) light(document.elementFromPoint(at.x, at.y));
      if (at) void endFileDrag(at.x, at.y, at.shift);
      else cancelFileDrag();
    };
    const up = (ev: PointerEvent) => finish({ x: ev.clientX, y: ev.clientY, shift: ev.shiftKey });
    const cancel = () => finish(null);
    const key = (ev: KeyboardEvent) => {
      // 움직이지 않고 Shift만 눌러도 놓을 방식이 바로 바뀐다.
      if (ev.key === 'Shift' && ghost) return moveFileDrag(last.x, last.y, true);
      if (ev.key !== 'Escape' || !ghost) return;
      ev.preventDefault();
      ev.stopPropagation();
      cancel();
    };
    window.addEventListener('pointermove', move, true);
    window.addEventListener('pointerup', up, true);
    window.addEventListener('pointercancel', cancel, true);
    window.addEventListener('keydown', key, true);
    window.addEventListener('blur', cancel);
  };

  const fileMenu = async (row: EntryRow, e: MouseEvent) => {
    e.preventDefault();
    if (!tree.isPicked(row.path)) tree.select(row.path, row.isDir);
    const ro = tree.preview();
    const items: MenuItem[] = [
      { id: 'newFile', label: t('files.newFile'), disabled: ro },
      { id: 'newFolder', label: t('files.newFolder'), disabled: ro },
      ...(deviceOf(row.path) === LOCAL ? [{ id: 'reveal', label: t('files.reveal'), keybinding: fileKeyLabel('reveal'), disabled: ro }] : []),
      { separator: true },
      { id: 'copyPath', label: t('files.copyPath'), keybinding: fileKeyLabel('copyPath') },
      { id: 'copyRelativePath', label: t('files.copyRelativePath'), keybinding: fileKeyLabel('copyRelativePath') },
      { separator: true },
      { id: 'rename', label: t('files.rename'), keybinding: fileKeyLabel('rename'), disabled: ro },
      { id: 'delete', label: t('files.delete'), keybinding: fileKeyLabel('remove'), disabled: ro },
    ];
    const picked = await openMenu(new DOMRect(e.clientX, e.clientY, 0, 0), items, { probe: 'overlay.rc-file' });
    await run(picked, row.path, row.isDir);
  };

  const rootMenu = async (row: RootRow, e: MouseEvent) => {
    e.preventDefault();
    if (!tree.isPicked(row.path)) tree.select(row.path, true);
    const ro = tree.preview();
    const picked = await openMenu(new DOMRect(e.clientX, e.clientY, 0, 0), [
      ...(deviceOf(row.path) === LOCAL ? [{ id: 'reveal', label: t('files.reveal'), keybinding: fileKeyLabel('reveal'), disabled: ro }] : []),
      { id: 'copyPath', label: t('files.copyPath'), keybinding: fileKeyLabel('copyPath') },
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
        return tree.copyPath(targets(path));
      case 'copyRelativePath':
        return tree.copyRelativePath(targets(path));
      case 'rename':
        if (!tree.roots().includes(path)) tree.setEditing({ mode: 'rename', path });
        return;
      case 'delete': {
        const all = targets(path);
        if (all.length > 1) return tree.trashMany(all);
        if (!tree.roots().includes(path)) return tree.trash(path);
      }
    }
  };

  /** `once`: 한 번 누른 것. 코드 그래프가 열려 있으면 파일을 열지 않고 거기서 고른다. */
  const activate = (v: Line, once = false) => {
    selectView(v);
    if (v.type !== 'entry') return void tree.toggle(v.row.path);
    if (v.row.isDir) return void tree.toggle(v.row.path, v.row.chain);
    if (once && pickFile(v.row.path)) return;
    tree.open(v.row.path);
  };

  // 트리에 초점이 있을 때의 키(VS Code 탐색기와 같음). 키 글자는 ⌥가 바꾸므로 물리 키(code)로 본다.
  const onKey = (e: KeyboardEvent) => {
    if (e.target !== el) return;
    const list = entries();
    const cur = current();
    const i = cur ? list.indexOf(cur) : -1;
    const handled = () => {
      e.preventDefault();
      e.stopPropagation();
    };
    if (!hasControlModifier(e) && e.code.startsWith('Arrow')) {
      if (e.code === 'ArrowDown' || e.code === 'ArrowUp') {
        const next = list[Math.min(list.length - 1, Math.max(0, i + (e.code === 'ArrowDown' ? 1 : -1)))];
        if (next && e.shiftKey && cur) rangeTo(next);
        else if (next) selectView(next);
        return handled();
      }
      if (!cur) return;
      const open = cur.row.open;
      const dir = isDirLine(cur);
      if (e.code === 'ArrowRight') {
        if (dir && !open) void tree.toggle(cur.row.path);
        else if (dir && list[i + 1]) selectView(list[i + 1]);
        return handled();
      }
      if (e.code === 'ArrowLeft') {
        if (dir && open && cur.type === 'section') void tree.toggle(cur.row.path);
        else if (dir && open) tree.collapse(cur.type === 'entry' ? cur.row.chain : [cur.row.path]);
        else if (cur.type === 'entry') {
          const parent = parentOf(cur.row.chain[0]);
          // 섹션에 바로 넣은 항목의 위 줄은 그 섹션의 머리다.
          const up = cur.row.placed ? list.slice(0, i).filter((v) => v.type === 'section').at(-1) : list.find((v) => v.row.path === parent);
          if (up) selectView(up);
        }
        return handled();
      }
      return;
    }
    if (!cur || (cur.type === 'section' && !targets(cur.row.path).length)) return;
    if (matches(fileKeys.remove, e) && (cur.type === 'entry' || targets(cur.row.path).length > 1)) {
      void run('delete', cur.row.path, isDirLine(cur));
      return handled();
    }
    if (matches(fileKeys.rename, e) && cur.type === 'entry' && !tree.preview()) {
      tree.setEditing({ mode: 'rename', path: cur.row.path });
      return handled();
    }
    if (matches(fileKeys.open, e)) {
      activate(cur);
      return handled();
    }
    if (matches(fileKeys.reveal, e) && !tree.preview() && cur.type !== 'section') {
      void tree.revealInFinder(cur.row.path);
      return handled();
    }
    const relative = matches(fileKeys.copyRelativePath, e);
    if (relative || matches(fileKeys.copyPath, e)) {
      void (relative ? tree.copyRelativePath(targets(cur.row.path)) : tree.copyPath(targets(cur.row.path)));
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
              onClick={(e) => click(rv(), e)}
              onPointerDown={(e) => startDrag(rv(), e)}
              onMenu={(e) => void rootMenu(rv().row, e)}
            />
          )}
        </Match>
        <Match when={v()?.type === 'section' && (v() as Extract<View, { type: 'section' }>)}>
          {(sv) => (
            <div
              class="rsec"
              classList={{ sel: tree.isPicked(sv().row.path) }}
              data-probe="files.section"
              onClick={(e) => click(sv(), e)}
              onContextMenu={(e) => e.preventDefault()}
            >
              <Chevron dir={sv().row.open ? 'down' : 'right'} kind="toggle" />
              <span class="rn">{sv().row.name}</span>
            </div>
          )}
        </Match>
        <Match when={v()?.type === 'entry' && (v() as Extract<View, { type: 'entry' }>)}>
          {(ev) => (
            <FileRow
              tree={tree}
              row={ev().row}
              onClick={(e) => click(ev(), e)}
              onPointerDown={(e) => startDrag(ev(), e)}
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
    <div
      class="ftree"
      ref={el}
      tabindex={0}
      data-probe="files.tree"
      onKeyDown={onKey}
      onPointerMove={(e) => e.buttons === 0 && light(e.target)}
      onPointerLeave={() => light(null)}
    >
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

function RootHeader(props: {
  tree: FileTree;
  row: RootRow;
  onClick: (e: MouseEvent) => void;
  onPointerDown: (e: PointerEvent) => void;
  onMenu: (e: MouseEvent) => void;
}) {
  const name = () => nameOf(props.row.path) || props.row.path;
  const extra = () => props.row.path !== props.tree.key;
  return (
    <div
      class="rsec"
      classList={{ sel: props.tree.isPicked(props.row.path) }}
      data-probe="files.root"
      data-path={props.row.path}
      title={displayPath(props.row.path)}
      onClick={(e) => props.onClick(e)}
      onPointerDown={(e) => props.onPointerDown(e)}
      onContextMenu={(e) => props.onMenu(e)}
    >
      <Chevron dir={props.row.open ? 'down' : 'right'} kind="toggle" />
      <span class="rn">{name()}</span>
      {/* 레포 뿌리는 브랜치 이름을, 더한 뿌리는 부모 폴더를 흐리게 적는다. */}
      <span class="meta" data-slot={extra() ? undefined : 'git-branch'}>
        {extra() ? displayPath(props.row.path, tildeParent(pathOf(props.row.path), homeOf(deviceOf(props.row.path)))) : props.tree.preview() ? '' : (branchOf(props.row.path) ?? '')}
      </span>
    </div>
  );
}

function FileRow(props: {
  tree: FileTree;
  row: EntryRow;
  onClick: (e: MouseEvent) => void;
  onPointerDown: (e: PointerEvent) => void;
  onMenu: (e: MouseEvent) => void;
  onDone: () => void;
}) {
  const sel = () => props.tree.isPicked(props.row.path);
  const git = () => (props.tree.preview() ? null : gitMark(props.row.path));
  // 변경 표시가 없는 줄만 무시 색으로 칠한다(VS Code와 같이 변경 색이 앞선다).
  const ignored = () => !props.tree.preview() && git() === null && gitIgnored(props.row.path);
  const place = () =>
    props.row.placed ? displayPath(props.row.path, placeOf(pathOf(props.row.chain[0]), props.tree.roots().map(pathOf), homeOf(deviceOf(props.row.path)))) : '';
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
      data-dir={props.row.isDir ? '' : undefined}
      data-git={git()?.cls}
      onClick={(e) => props.onClick(e)}
      onPointerDown={(e) => props.onPointerDown(e)}
      onContextMenu={(e) => props.onMenu(e)}
    >
      <span class="tw" data-probe="files.row.twist">
        <Show when={props.row.isDir}>
          <Chevron dir={props.row.open ? 'down' : 'right'} kind="toggle" />
        </Show>
      </span>
      {/* 그림은 WebKit이 기본으로 끌어 가 줄 끌기(포인터)를 가로챈다(research 13 8절). */}
      <img class="fi" src={fileIconUrl(nameOf(props.row.path), props.row.isDir)} alt="" draggable={false} />
      <Show
        when={renaming()}
        fallback={
          <span class="nm" title={displayPath(props.row.path)}>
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
      <Show when={place()}>
        <span class="from">{place()}</span>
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
