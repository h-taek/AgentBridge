// 검색 창 연결(대조 장부 207~220): 키 처리와 열기가 실제 store·명령 등록부에 닿는다. core 연결·앱 저장소·파일 백엔드는 가짜다.
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { SessionListItem } from '@ergane/ui/protocol';

const ran = vi.fn();
let listGate: Promise<void> | null = null;
let listed: SessionListItem[] = [];
const query = vi.fn(async (_m: string, _p: unknown) => ({ conversations: [], sessions: [] }) as unknown);
vi.mock('../../core/client', () => ({
  conn: () => ({ epoch: 1, state: 'ready' }),
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
  request: async (m: string, p: unknown) => {
    if (m !== 'session.list') return query(m, p);
    await listGate;
    return listed;
  },
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
}));
vi.mock('../../app_store/api', () => ({
  readAppSettings: async () => ({ confirmClose: false }),
  readWindowState: async () => null,
  writeWindowState: async () => {},
}));
/** 경로로 열기가 읽는 폴더들(끝이 '/'면 폴더 항목). 없는 폴더는 목록을 못 읽는다. */
const disk: Record<string, string[]> = {
  '/Users/me/': ['notes.md', 'Downloads/', 'Documents/'],
  '/Users/me/Downloads/': ['report.pdf'],
  '/Users/me/downloads/': ['report.pdf'],
  '/Users/me/Documents/': ['plan.md'],
  'ssh://box/Users/you/': ['a.txt'],
};
const listDir = async (dir: string) => {
  if (!disk[dir]) throw new Error(`no such folder: ${dir}`);
  return disk[dir].map((n) => {
    const isDir = n.endsWith('/');
    const name = isDir ? n.slice(0, -1) : n;
    return { name, path: `${dir}${name}`, isDir, isSymlink: false };
  });
};
vi.mock('../../panels/files/api', () => ({
  fsFind: vi.fn(async () => [{ path: '/ws/src/pty.rs', root: '/ws', relative: 'ws/src/pty.rs' }]),
  fsFindCancel: vi.fn(async () => undefined),
  fsList: vi.fn((dir: string) => listDir(dir)),
  fsRealPath: vi.fn(async (path: string) => path),
}));
vi.mock('../../core/home', () => ({ homeOf: (device: string) => (device === 'box' ? '/Users/you' : '/Users/me') }));
vi.mock('..', () => ({
  holdOverlay: () => () => {},
  toast: vi.fn(async () => null),
  overlayState: { dialog: () => null, menu: () => null },
}));

const session: SessionListItem = {
  sessionId: 's1',
  model: 'claude',
  modelSessionId: null,
  createdAt: '2026-12-01T00:00:00Z',
  closedAt: null,
  running: true,
  activity: 'idle',
  cwd: '/ws',
  viewers: 0,
  title: 'pty work',
};

// jsdom에는 scrollIntoView가 없다.
Element.prototype.scrollIntoView = () => {};

const wait = (ms = 250) => new Promise((r) => setTimeout(r, ms));

async function boot() {
  vi.resetModules();
  listGate = null;
  listed = [session];
  const store = await import('../../state/store');
  const registry = await import('../../commands/registry');
  registry.registerCommand({ id: 'x.pty', titleKey: 'x.pty', descKey: 'x.pty.d', run: ran });
  await import('./commands');
  store.openWorkspace('/ws');
  await wait(20);
  return { store, registry };
}

const press = (init: KeyboardEventInit) =>
  window.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init }));
const type = async (text: string) => {
  const input = document.querySelector<HTMLInputElement>('.spot input')!;
  input.value = text;
  input.dispatchEvent(new InputEvent('input', { bubbles: true }));
  await wait();
};
const rows = () => [...document.querySelectorAll('.spot .it:not(.none)')].map((r) => r.querySelector('b')!.textContent);
const value = () => document.querySelector<HTMLInputElement>('.spot input')!.value;

afterEach(() => {
  // 열린 채 끝난 시험의 창이 window 키 처리기를 남기지 않게 닫는다.
  press({ key: 'Escape', code: 'Escape' });
  document.body.innerHTML = '';
  ran.mockClear();
});

describe('search window', () => {
  // 잡는 결함: ⌘↵가 옆 칸 대신 초점 그룹에 열거나, ↑↓가 묶음 순서를 따르지 않아 다른 줄이 열린다(장부 219·220).
  it('opens the chosen file beside on ⌘↵ and closes', async () => {
    const { store, registry } = await boot();
    await registry.runCommand('search.open');
    await type('pty');
    expect(rows()).toEqual(['pty work', 'pty.rs', 'x.pty']);
    press({ key: 'ArrowDown', code: 'ArrowDown' });
    press({ key: 'Enter', code: 'Enter', metaKey: true });
    const w = store.state.workspaces[0];
    expect(Object.keys(w.groups)).toHaveLength(2);
    expect(Object.values(w.groups).flatMap((g) => g.tabs.map((t) => t.data))).toEqual([{ path: '/ws/src/pty.rs' }]);
    expect(document.querySelector('.spot')).toBeNull();
  });

  // 잡는 결함: 한글 조합 중 Enter(글자 확정)가 항목을 열어 버린다.
  it('ignores Enter while composing', async () => {
    const { registry } = await boot();
    await registry.runCommand('search.open');
    await type('>pty');
    press({ key: 'Enter', code: 'Enter', isComposing: true });
    expect(ran).not.toHaveBeenCalled();
    expect(document.querySelector('.spot')).not.toBeNull();
  });

  // 잡는 결함: ⌘⇧P가 빈 검색 창을 열어 세션·파일이 섞이거나, 그 뒤 ⌘K로 연 창에 '>'가 남아 명령만 보인다.
  it("opens with '>' on ⌘⇧P and lists only commands, and ⌘K opens empty afterwards", async () => {
    const { registry } = await boot();
    await registry.runCommand('search.commands');
    await wait();
    expect(document.querySelector<HTMLInputElement>('.spot input')!.value).toBe('>');
    await type('>pty');
    expect(rows()).toEqual(['x.pty']);
    press({ key: 'Escape', code: 'Escape' });
    await registry.runCommand('search.open');
    expect(document.querySelector<HTMLInputElement>('.spot input')!.value).toBe('');
  });

  // 잡는 결함: '>'로 시작해도 세션·파일이 섞이거나, 고른 명령이 실행되지 않는다. Esc가 창을 닫지 않는다(장부 209·211).
  it("lists only commands after '>', runs the chosen one on Enter, and Esc closes", async () => {
    const { registry } = await boot();
    await registry.runCommand('search.open');
    await type('>pty');
    expect(rows()).toEqual(['x.pty']);
    press({ key: 'Enter', code: 'Enter' });
    expect(ran).toHaveBeenCalledTimes(1);

    await registry.runCommand('search.open');
    expect(document.querySelector('.spot')).not.toBeNull();
    press({ key: 'Escape', code: 'Escape' });
    expect(document.querySelector('.spot')).toBeNull();
  });
});

describe('global shortcuts while the search window is open', () => {
  // 잡는 결함: 검색 창이 떠 있어도 전역 단축키(⌘N 등)가 창 뒤에서 실행된다. ⌘K는 창을 닫는다.
  it('blocks other shortcuts and lets ⌘K close the window', async () => {
    const { registry } = await boot();
    registry.registerCommand({ id: 'x.new', titleKey: 'x.new', descKey: 'x.new.d', keybinding: 'Cmd+N', run: ran });
    const off = registry.listenKeybindings();
    try {
      press({ key: 'k', code: 'KeyK', metaKey: true });
      expect(document.querySelector('.spot')).not.toBeNull();
      press({ key: 'n', code: 'KeyN', metaKey: true });
      expect(ran).not.toHaveBeenCalled();
      press({ key: 'k', code: 'KeyK', metaKey: true });
      expect(document.querySelector('.spot')).toBeNull();
      press({ key: 'n', code: 'KeyN', metaKey: true });
      expect(ran).toHaveBeenCalledTimes(1);
    } finally {
      off();
    }
  });
});

describe('selection and focus', () => {
  // 잡는 결함: 처음 고른 줄(기본 첫 줄)이 키로 고정되지 않아, 느린 묶음의 결과가 위에 오면 ↵가 다른 줄을 연다.
  it('keeps the default first row when a slow group puts rows above it', async () => {
    const { registry } = await boot();
    const files = await import('../../panels/files/api');
    let resolve!: (v: { path: string; root: string; relative: string }[]) => void;
    vi.mocked(files.fsFind).mockImplementationOnce(() => new Promise((r) => (resolve = r)));
    await registry.runCommand('search.open');
    await type('x.pt');
    expect(rows()).toEqual(['x.pty']);
    resolve([{ path: '/ws/src/pty.rs', root: '/ws', relative: 'ws/src/pty.rs' }]);
    await wait(20);
    expect(rows()).toEqual(['pty.rs', 'x.pty']);
    press({ key: 'Enter', code: 'Enter' });
    expect(ran).toHaveBeenCalledTimes(1);
  });

  // 잡는 결함: 느린 세션 조회 중 Esc로 닫고 ⌘K로 다시 열면, 앞 조회가 끝나며 새 창을 닫고 옛 세션을 연다.
  it('ignores a slow session lookup that finishes after the window was closed and reopened', async () => {
    const { registry, store } = await boot();
    const gone = { ...session, sessionId: 's9', title: 'late' };
    query.mockImplementationOnce(async () => ({
      sessions: [],
      conversations: [{ source: 'turn', workspaceId: 'id:/ws', sessionId: 's9', turnId: 't1', title: 'late', excerpt: 'zzz', updatedAt: '2026-12-10T00:00:00Z' }],
    }));
    const files = await import('../../panels/files/api');
    vi.mocked(files.fsFind).mockImplementationOnce(async () => []);
    await registry.runCommand('search.open');
    await type('zzz');
    let release!: () => void;
    listGate = new Promise((r) => (release = r));
    listed = [session, gone];
    press({ key: 'Enter', code: 'Enter' });
    press({ key: 'Escape', code: 'Escape' });
    await registry.runCommand('search.open');
    release();
    await wait(20);
    expect(document.querySelector('.spot')).not.toBeNull();
    const tabs = store.state.workspaces[0].groups;
    expect(Object.values(tabs).flatMap((g) => g.tabs)).toEqual([]);
  });

  // 잡는 결함: 고른 줄을 자리 번호로만 기억해, 느린 묶음의 결과가 고른 줄 위에 끼면 ↵가 다른 줄을 연다.
  it('keeps the chosen row when a slow group inserts rows above it', async () => {
    const { registry } = await boot();
    const files = await import('../../panels/files/api');
    let resolve!: (v: { path: string; root: string; relative: string }[]) => void;
    vi.mocked(files.fsFind).mockImplementationOnce(() => new Promise((r) => (resolve = r)));
    await registry.runCommand('search.open');
    await type('pty');
    expect(rows()).toEqual(['pty work', 'x.pty']);
    press({ key: 'ArrowDown', code: 'ArrowDown' });
    resolve([{ path: '/ws/src/pty.rs', root: '/ws', relative: 'ws/src/pty.rs' }]);
    await wait(20);
    expect(rows()).toEqual(['pty work', 'pty.rs', 'x.pty']);
    press({ key: 'Enter', code: 'Enter' });
    expect(ran).toHaveBeenCalledTimes(1);
  });

  // 잡는 결함: 글자를 바꾼 직후(디바운스·요청 중) 앞 검색어의 파일·대화 줄이 남아, 그 줄을 눌러 지금 글자와 상관없는 곳을 연다.
  it('drops the previous text results of the slow groups as soon as the text changes', async () => {
    const { registry } = await boot();
    await registry.runCommand('search.open');
    await type('pty');
    expect(rows()).toContain('pty.rs');
    const input = document.querySelector<HTMLInputElement>('.spot input')!;
    input.value = 'pt';
    input.dispatchEvent(new InputEvent('input', { bubbles: true }));
    expect(rows()).not.toContain('pty.rs');
  });

  // 잡는 결함: ⌘K로 닫으면 초점이 열기 전 자리로 돌아오지 않아 터미널에 바로 칠 수 없다(닫는 모든 길이 한 곳에서 돌린다).
  it('returns focus to where it was when the window closes', async () => {
    const { registry } = await boot();
    const before = document.createElement('button');
    document.body.appendChild(before);
    before.focus();
    await registry.runCommand('search.open');
    expect(document.activeElement).not.toBe(before);
    await registry.runCommand('search.open');
    expect(document.querySelector('.spot')).toBeNull();
    expect(document.activeElement).toBe(before);
  });

  // 잡는 결함: 원문 턴의 세션이 지워졌으면 ↵가 아무 일도 안 하고 창만 닫혀 사용자는 이유를 모른다.
  it('warns and stays open when the turn session is gone', async () => {
    const { registry } = await boot();
    const overlays = await import('..');
    const files = await import('../../panels/files/api');
    vi.mocked(files.fsFind).mockImplementationOnce(async () => []);
    query.mockImplementationOnce(async () => ({
      sessions: [],
      conversations: [{ source: 'turn', workspaceId: 'id:/ws', sessionId: 's-gone', turnId: 't1', title: 'gone', excerpt: 'zzz', updatedAt: '2026-12-10T00:00:00Z' }],
    }));
    await registry.runCommand('search.open');
    await type('zzz');
    expect(rows()).toEqual(['gone']);
    press({ key: 'Enter', code: 'Enter' });
    await wait(20);
    const { t } = await import('../../i18n');
    expect(overlays.toast).toHaveBeenCalledWith({ kind: 'warn', message: t('search.sessionNotFound') });
    expect(document.querySelector('.spot')).not.toBeNull();
  });
});

describe('open by path', () => {
  const opened = (store: Awaited<ReturnType<typeof boot>>['store']) =>
    store.state.workspaces.flatMap((w) => Object.values(w.groups).flatMap((g) => g.tabs.map((t) => (t.data as { path: string }).path)));
  const enter = async (metaKey = false) => {
    press({ key: 'Enter', code: 'Enter', metaKey });
    await wait(20);
  };

  // 잡는 결함: ⇧⌘G가 홈 폴더를 보이지 않거나, 폴더를 고르면 창이 닫히거나 그 안을 안 보이고, ⌘↵가 옆 칸에 열지 않는다.
  it('starts in the home folder, goes into a chosen folder and opens a file beside on ⌘↵', async () => {
    const { store, registry } = await boot();
    await registry.runCommand('search.path');
    await wait(20);
    expect(value()).toBe('$');
    expect(rows()).toEqual(['Documents', 'Downloads', 'notes.md']);
    press({ key: 'ArrowDown', code: 'ArrowDown' });
    await enter();
    expect(value()).toBe('$~/Downloads/');
    expect(rows()).toEqual(['report.pdf']);
    await enter(true);
    expect(Object.keys(store.state.workspaces[0].groups)).toHaveLength(2);
    expect(opened(store)).toEqual(['/Users/me/Downloads/report.pdf']);
    expect(document.querySelector('.spot')).toBeNull();
  });

  // 잡는 결함: 없는 경로(쳤거나, 목록을 읽은 뒤 지워진 파일)가 빈 '(삭제됨)' 탭으로 열려, 글을 치면 그 파일이 생긴다.
  it('opens nothing for a path that is not there', async () => {
    const { store, registry } = await boot();
    const files = await import('../../panels/files/api');
    await registry.runCommand('search.path');
    await type('$~/Downloads/none.txt');
    expect(document.querySelector('.spot .none')).not.toBeNull();
    await enter();
    await type('$~/Downloads/re');
    expect(rows()).toEqual(['report.pdf']);
    vi.mocked(files.fsRealPath).mockRejectedValueOnce(new Error('gone'));
    vi.mocked(files.fsList).mockResolvedValueOnce([]);
    await enter();
    expect(opened(store)).toEqual([]);
    expect(rows()).toEqual([]);
    expect(document.querySelector('.spot .none')).not.toBeNull();
  });

  // 잡는 결함: 소문자로 친 폴더 이름이 탭 경로에 남아 같은 파일이 두 탭으로 열린다. 반대로 링크를 푼 경로로 바꿔 고른 것과 다른
  // 경로가 열린다.
  it('opens with the on-disk letter case, but keeps the chosen path through a link', async () => {
    const { store, registry } = await boot();
    const files = await import('../../panels/files/api');
    vi.mocked(files.fsRealPath).mockResolvedValueOnce('/Users/me/Downloads/report.pdf');
    await registry.runCommand('search.path');
    await type('$~/downloads/report.pdf');
    await enter();
    expect(opened(store)).toEqual(['/Users/me/Downloads/report.pdf']);

    vi.mocked(files.fsRealPath).mockResolvedValueOnce('/Volumes/x/notes.md');
    await registry.runCommand('search.path');
    await type('$notes');
    await enter();
    expect(opened(store)).toContain('/Users/me/notes.md');
  });

  // 잡는 결함: 앞 폴더의 늦은 답이 지금 친 폴더의 목록을 덮는다.
  it('ignores a folder listing that arrives after the path moved on', async () => {
    const { registry } = await boot();
    const files = await import('../../panels/files/api');
    let release!: () => void;
    const late = new Promise<void>((r) => (release = r));
    await registry.runCommand('search.path');
    await wait(20);
    vi.mocked(files.fsList).mockImplementationOnce(async (dir) => (await late, listDir(dir)));
    await type('$~/Downloads/');
    await type('$~/Documents/');
    release();
    await wait(20);
    expect(rows()).toEqual(['plan.md']);
  });

  // 잡는 결함: 초점 워크스페이스가 원격 기기의 것인데 이 기기의 폴더를 보여, 원격 창에 이 기기의 파일이 열린다.
  it('lists and opens on the device of the focused workspace', async () => {
    const { store, registry } = await boot();
    store.openWorkspace('ssh://box/Users/you/ws');
    await registry.runCommand('search.path');
    await wait(20);
    expect(rows()).toEqual(['a.txt']);
    await enter();
    expect(opened(store)).toEqual(['ssh://box/Users/you/a.txt']);
  });

  // 잡는 결함: 열린 워크스페이스가 없는데 창이 떠서, 파일을 골라도 아무 데도 안 열린다(spec/02 6.4절).
  it('is not available without an open workspace', async () => {
    const { store, registry } = await boot();
    store.closeWorkspace('/ws');
    expect(await registry.runCommand('search.path')).toBe(false);
    expect(document.querySelector('.spot')).toBeNull();
  });
});
