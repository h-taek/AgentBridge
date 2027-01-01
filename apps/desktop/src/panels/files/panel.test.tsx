// 파일 패널 몸이 고른 줄·입력 줄을 스크롤 영역 안으로 데려오는 일과 여러 줄 고르기. fs·core 연결·Tauri는 가짜다(jsdom에는
// 배치가 없어 스크롤 영역의 높이·위치를 손으로 준다).
import { render } from 'solid-js/web';
import { describe, expect, it, vi } from 'vitest';
import type { FsEntry } from './api';

const disk = new Map<string, FsEntry[]>();
/** 휴지통으로 옮긴 경로(순서대로). */
const trashed: string[] = [];

vi.mock('./api', () => ({
  fsList: async (dir: string) => {
    const list = disk.get(dir);
    if (!list) throw new Error(`no ${dir}`);
    return list;
  },
  fsCreate: async () => undefined,
  fsRename: async () => undefined,
  fsReveal: async () => undefined,
  fsTrash: async (path: string) => {
    trashed.push(path);
  },
  onFsChanges: () => () => undefined,
}));
vi.mock('./roots', () => ({
  rootsOf: (p: string) => [p],
  addRoots: async () => undefined,
  removeRoot: async () => undefined,
  sectionsOf: () => [],
  followMoves: async () => undefined,
  ensureLayoutFile: async () => null,
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: async () => null }));
vi.mock('@tauri-apps/api/path', () => ({ homeDir: async () => '/Users/me' }));
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => undefined }));
vi.mock('../../overlays', () => ({ toast: async () => null, confirm: async () => null, openMenu: async () => null }));
vi.mock('../../shell/actions', () => ({ copyText: async () => undefined }));
vi.mock('../../core/client', () => ({
  request: async () => [],
  on: () => () => undefined,
  onReady: () => () => undefined,
  onWorkspaces: () => () => undefined,
  setWorkspaces: async () => ({ workspaces: [] }),
}));
vi.mock('../../app_store/api', () => ({
  readAppSettings: async () => ({}),
  readWindowState: async () => null,
  writeWindowState: async () => undefined,
}));

globalThis.ResizeObserver ??= class {
  observe() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

const store = await import('../../state/store');
const { treeFor } = await import('./controller');
const { FilesBody } = await import('./Panel');

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};
const dir = (path: string): FsEntry => ({ name: path.slice(path.lastIndexOf('/') + 1), path, isDir: true, isSymlink: false });
const file = (path: string): FsEntry => ({ ...dir(path), isDir: false });

/** 높이 100px 스크롤 영역에 패널 몸을 그린다. */
function mount(ws: string) {
  const sc = document.createElement('div');
  let top = 0;
  Object.defineProperty(sc, 'clientHeight', { value: 100 });
  Object.defineProperty(sc, 'scrollTop', { get: () => top, set: (v: number) => (top = v) });
  document.body.append(sc);
  const dispose = render(() => <FilesBody workspacePath={ws} cwd={ws} />, sc);
  /** 줄 `index`(뿌리 다음부터 22px씩)가 화면 안인지. */
  const shows = (index: number) => {
    const y = 22 + index * 22;
    return y >= top && y + 22 <= top + 100;
  };
  const scrollTo = (y: number) => {
    top = y;
    sc.dispatchEvent(new Event('scroll'));
  };
  return { dispose, shows, sc, scrollTo };
}

// 줄: 뿌리 → d(폴더) → f1…f50. 0번이 d다.
function seed(ws: string) {
  disk.set(ws, [dir(`${ws}/d`), ...Array.from({ length: 50 }, (_, i) => file(`${ws}/f${i + 1}`))]);
  disk.set(`${ws}/d`, [file(`${ws}/d/in.ts`)]);
  store.openWorkspace(ws);
}

describe('files panel scrolling', () => {
  // 잡는 결함: 패널이 닫혀 있던 동안(다른 쪽을 보던 동안) 고른 줄이 다시 열린 패널에서 화면 밖에 있어, 보이지 않는 줄에 ⌘⌫가
  // 걸린다.
  it('brings a selection made while the panel was away into view on mount', async () => {
    seed('/m');
    const tree = treeFor('/m');
    await tree.load('/m');
    tree.select('/m/f40');
    const { dispose, shows } = mount('/m');
    await settle();
    expect(shows(40)).toBe(true);
    dispose();
  });

  // 잡는 결함: 고른 줄이 아직 목록에 없다가(위 폴더를 읽는 중, 막 만든 파일) 나타날 때 화면 밖에 남는다.
  it('brings the selected row into view when it appears', async () => {
    seed('/n');
    const tree = treeFor('/n');
    await tree.load('/n');
    const { dispose, shows } = mount('/n');
    await settle();
    tree.select('/n/f99');
    await settle();
    disk.set('/n', [...disk.get('/n')!, file('/n/f99')]);
    await tree.load('/n');
    await settle();
    // 줄: d(0), f1…f50(1…50), f99(51)
    expect(shows(51)).toBe(true);
    dispose();
  });

  // 잡는 결함: 이름을 고치는 줄을 스크롤해 화면 밖으로 보내면 그 줄이 그려지지 않아 입력 칸과 초점을 잃는다.
  it('keeps the name input and its focus while the row scrolls away', async () => {
    seed('/s');
    const tree = treeFor('/s');
    await tree.load('/s');
    const { dispose, sc, scrollTo } = mount('/s');
    await settle();
    tree.setEditing({ mode: 'rename', path: '/s/f1' });
    await settle();
    const input = sc.querySelector<HTMLInputElement>('input.fin')!;
    expect(document.activeElement).toBe(input);
    scrollTo(1000);
    await settle();
    expect(input.isConnected).toBe(true);
    expect(document.activeElement).toBe(input);
    tree.setEditing(null);
    dispose();
  });

  // 잡는 결함: 화면 밖 폴더에 새 파일을 만들면 이름 칸이 화면 밖에 열려 무엇을 입력하는지 보이지 않는다.
  it('brings the new name input into view', async () => {
    disk.set('/o', Array.from({ length: 50 }, (_, i) => dir(`/o/d${i + 1}`)));
    disk.set('/o/d50', []);
    store.openWorkspace('/o');
    const tree = treeFor('/o');
    await tree.load('/o');
    const { dispose, shows } = mount('/o');
    await settle();
    await tree.startNew(false, { path: '/o/d50', isDir: true });
    await settle();
    // 줄: d1…d50(0…49), 새 이름 칸(50)
    expect(shows(50)).toBe(true);
    tree.setEditing(null);
    dispose();
  });
});

describe('files panel multi-select', () => {
  const row = (sc: HTMLElement, path: string) => sc.querySelector<HTMLElement>(`[data-path="${path}"]`)!;
  const press = (el: HTMLElement, mods: { metaKey?: boolean; shiftKey?: boolean } = {}) =>
    el.dispatchEvent(new MouseEvent('click', { bubbles: true, ...mods }));
  const picked = (sc: HTMLElement) => [...sc.querySelectorAll('.sel')].map((e) => e.getAttribute('data-path'));
  const openTabs = (ws: string) =>
    Object.values(store.state.workspaces.find((w) => w.path === ws)?.groups ?? {}).flatMap((g) =>
      g.tabs.map((t) => (t.data as { path?: string }).path),
    );
  const deleteKey = (sc: HTMLElement) =>
    sc.querySelector('.ftree')!.dispatchEvent(new KeyboardEvent('keydown', { code: 'Backspace', metaKey: true, bubbles: true }));

  // 잡는 결함: ⌘클릭·⇧클릭이 선택을 한 줄로 덮거나 파일을 열고, ⇧클릭 범위가 기준 줄(마지막 ⌘클릭)이 아닌 곳에서 시작하며,
  // ⌘⌫가 고른 줄 중 하나만 지운다(spec/02 6.1절).
  // 패널을 먼저 띄워 트리가 패널 안에서 처음 만들어지게 한다(그때 만든 선택 계산이 패널의 다시 계산에 버려져 표시가 안 붙던 결함).
  it('adds with ⌘-click, ranges with ⇧-click from the last ⌘-clicked row, and deletes every picked row', async () => {
    seed('/k');
    const { dispose, sc } = mount('/k');
    await settle();
    const tree = treeFor('/k');
    await tree.load('/k');
    await settle();
    press(row(sc, '/k/f1'));
    press(row(sc, '/k/f3'), { metaKey: true });
    await settle();
    expect(picked(sc)).toEqual(['/k/f1', '/k/f3']);
    press(row(sc, '/k/f5'), { shiftKey: true });
    await settle();
    expect(picked(sc)).toEqual(['/k/f3', '/k/f4', '/k/f5']);
    expect(openTabs('/k')).toEqual(['/k/f1']);
    trashed.length = 0;
    deleteKey(sc);
    await settle();
    expect(trashed).toEqual(['/k/f3', '/k/f4', '/k/f5']);
    dispose();
  });

  // 잡는 결함: 폴더와 그 안의 파일을 함께 골라 지우면 폴더가 먼저 휴지통으로 간 뒤 안의 파일을 또 옮기려다 실패를 띄운다.
  it('moves a picked folder to the trash once, without the picked rows inside it', async () => {
    seed('/q');
    const tree = treeFor('/q');
    await tree.load('/q');
    await tree.expand('/q/d');
    const { dispose, sc } = mount('/q');
    await settle();
    // 그냥 누르면 폴더가 접힌다. ⌘클릭으로 고른다.
    press(row(sc, '/q/d'), { metaKey: true });
    press(row(sc, '/q/d/in.ts'), { shiftKey: true });
    await settle();
    trashed.length = 0;
    deleteKey(sc);
    await settle();
    expect(trashed).toEqual(['/q/d']);
    dispose();
  });
});

describe('files panel compacted folders', () => {
  // 잡는 결함: 합친 폴더를 접어도 읽어 둔 하위 폴더 이름이 줄에 남는다. 접고 펼 때 줄이 가리키는 폴더가 바뀌어 선택 표시가
  // 사라진다(새 파일 칸을 취소해 다시 합쳐질 때도). 기대값: 접으면 바깥 폴더 이름만, 펼치면 `a/b/c`.
  it('shows only the outer name when collapsed and keeps the row selected across both states', async () => {
    disk.set('/t', [dir('/t/a')]);
    disk.set('/t/a', [dir('/t/a/b')]);
    disk.set('/t/a/b', [dir('/t/a/b/c')]);
    disk.set('/t/a/b/c', [file('/t/a/b/c/x.ts')]);
    store.openWorkspace('/t');
    const tree = treeFor('/t');
    await tree.load('/t');
    const { dispose, sc } = mount('/t');
    await settle();
    const first = () => {
      const row = sc.querySelector<HTMLElement>('.fr')!;
      return [row.textContent, row.dataset.path, row.classList.contains('sel')];
    };
    const press = async () => {
      sc.querySelector('.fr')!.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      await settle();
    };
    await press();
    expect(first()).toEqual(['a/b/c', '/t/a/b/c', true]);
    await press();
    expect(first()).toEqual(['a', '/t/a', true]);
    await tree.startNew(false, { path: '/t/a', isDir: true });
    tree.setEditing(null);
    await settle();
    expect(first()).toEqual(['a/b/c', '/t/a/b/c', true]);
    dispose();
  });
});

describe('files panel drag', () => {
  // 잡는 결함: 줄 아이콘(<img>)을 WebKit이 기본으로 끌어 가 줄 끌기(포인터)가 멈춘다 — 이름표가 그 자리에 굳고 놓을 자리가 뜨지
  // 않으며 놓아도 아무 일이 없다(research 13 8절). jsdom은 WebKit 끌기를 돌리지 않아 그 막음 속성으로 본다.
  it('keeps row icons out of the web engine drag', async () => {
    seed('/g');
    await treeFor('/g').load('/g');
    const { dispose, sc } = mount('/g');
    await settle();
    const icons = [...sc.querySelectorAll<HTMLImageElement>('.fr img')];
    expect(icons.length).toBeGreaterThan(0);
    expect(icons.every((i) => i.getAttribute('draggable') === 'false')).toBe(true);
    dispose();
  });
});

describe('files panel with the code graph open', () => {
  // 잡는 결함: 그래프에서 고르려고 누른 파일이 편집기 탭으로 열려 그래프가 닫히거나, 두 번 눌러도 열리지 않는다. 색인에 없는 파일이
  // 눌러도 아무 반응이 없다.
  it('gives the graph a single click and opens a tab on a double click or for a file the graph does not know', async () => {
    const { takeFileClicks } = await import('./pick');
    seed('/g');
    await treeFor('/g').load('/g');
    const { dispose, sc } = mount('/g');
    await settle();
    const taken: string[] = [];
    const release = takeFileClicks((path) => path === '/g/f1' && taken.push(path) > 0);
    const press = (name: string, detail: number) => {
      const row = [...sc.querySelectorAll<HTMLElement>('.fr')].find((r) => r.textContent === name)!;
      row.dispatchEvent(new MouseEvent('click', { bubbles: true, detail }));
    };
    const opened = () => Object.values(store.state.workspaces.find((w) => w.path === '/g')!.groups).flatMap((g) => g.tabs.map((x) => x.title));
    press('f1', 1);
    expect([taken, opened()]).toEqual([['/g/f1'], []]);
    press('f1', 2);
    expect([taken, opened()]).toEqual([['/g/f1'], ['f1']]);
    press('f2', 1);
    expect(opened()).toEqual(['f1', 'f2']);
    release();
    dispose();
  });
});
