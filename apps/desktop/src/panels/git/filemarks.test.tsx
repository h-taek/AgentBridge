// 파일 패널 줄에 git 표시가 실제로 붙는지(files/Panel.tsx ↔ git/marks.ts 연결). 백엔드·core·Tauri는 가짜다.
import { render } from 'solid-js/web';
import { describe, expect, it, vi } from 'vitest';
import type { FsEntry } from '../files/api';
import type { GitStatus } from './api';

const disk = new Map<string, FsEntry[]>();
const gitStatus = vi.hoisted(() => vi.fn());
const gitWatchSet = vi.hoisted(() => vi.fn(async (_items: unknown[]) => undefined));
vi.mock('../files/api', () => ({
  fsList: async (dir: string) => disk.get(dir) ?? [],
  fsCreate: async () => undefined,
  fsRename: async () => undefined,
  fsReveal: async () => undefined,
  fsTrash: async () => undefined,
  onFsChanges: () => () => undefined,
}));
vi.mock('../files/roots', () => ({
  rootsOf: (p: string) => [p],
  addRoots: async () => undefined,
  removeRoot: async () => undefined,
  sectionsOf: () => [],
}));
vi.mock('./api', () => ({
  gitStatus,
  gitGraph: async () => ({ commits: [], hasMore: false }),
  gitCommitFiles: async () => [],
  gitWatchSet,
  onGitChanged: () => () => {},
  isNotRepo: () => false,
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
vi.mock('../../app_store/api', () => ({ readAppSettings: async () => ({}), readWindowState: async () => null, writeWindowState: async () => undefined }));

globalThis.ResizeObserver ??= class {
  observe() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
};
const entry = (path: string, isDir: boolean): FsEntry => ({ name: path.slice(path.lastIndexOf('/') + 1), path, isDir, isSymlink: false });

const status = (over: Partial<GitStatus>): GitStatus => ({
  root: '/r',
  prefix: '',
  branch: { head: 'develop', oid: 'abc', upstream: null, ahead: 0, behind: 0 },
  staged: [],
  changes: [],
  operation: null,
  conflicts: 0,
  ignored: [],
  ...over,
});

describe('git marks in the file tree', () => {
  // 잡는 결함: 파일 패널과 git 상태가 이어지지 않으면 줄 색·글자·뿌리 브랜치 이름이 안 뜬다(목업 01·04).
  it('colors changed files and their folders, shows the letter and the branch name on the root', async () => {
    gitStatus.mockResolvedValue(
      status({
        changes: [{ path: 'src/a.rs', status: 'M' }, { path: 'new.txt', status: 'U' }],
        staged: [{ path: 'src/b.rs', status: 'A' }],
        ignored: ['dist/', 'src/a.rs'],
      }),
    );
    disk.set('/r', [entry('/r/src', true), entry('/r/new.txt', false), entry('/r/clean.txt', false), entry('/r/dist', true)]);
    disk.set('/r/src', [entry('/r/src/a.rs', false), entry('/r/src/b.rs', false)]);
    const store = await import('../../state/store');
    const { treeFor } = await import('../files/controller');
    const { FilesBody } = await import('../files/Panel');
    store.openWorkspace('/r');
    const tree = treeFor('/r');
    await tree.load('/r');
    await tree.load('/r/src');
    await tree.expand('/r/src');
    const sc = document.createElement('div');
    Object.defineProperty(sc, 'clientHeight', { value: 400 });
    document.body.append(sc);
    const dispose = render(() => <FilesBody workspacePath="/r" cwd="/r" />, sc);
    await settle();
    const row = (p: string) => sc.querySelector<HTMLElement>(`[data-path="${p}"]`)!;
    expect(row('/r/src/a.rs').classList.contains('git-m')).toBe(true);
    expect(row('/r/src/a.rs').querySelector('.g')!.textContent).toBe('M');
    expect(row('/r/src/b.rs').classList.contains('git-u')).toBe(true);
    expect(row('/r/src/b.rs').querySelector('.g')!.textContent).toBe('A');
    expect(row('/r/new.txt').querySelector('.g')!.textContent).toBe('U');
    expect(row('/r/src').classList.contains('git-m')).toBe(true);
    expect(row('/r/src').querySelector('.g')!.textContent).toBe('');
    expect(row('/r/clean.txt').className).not.toContain('git-');
    // 무시된 폴더는 흐리게, 무시 패턴에 걸려도 변경이 있으면 변경 색이 앞선다(VS Code).
    expect(row('/r/dist').classList.contains('git-ignored')).toBe(true);
    expect(row('/r/src/a.rs').classList.contains('git-ignored')).toBe(false);
    expect(sc.querySelector('[data-probe="files.root"] .meta')!.textContent).toBe('develop');
    // 파일 패널을 보는 동안(Git 패널이 닫혀 있어도) 그 저장소의 감시를 잡고, 패널이 사라지면 놓는다.
    expect(gitWatchSet).toHaveBeenLastCalledWith([{ cwd: '/r', workTree: false }], '');
    dispose();
    await settle();
    expect(gitWatchSet).toHaveBeenLastCalledWith([], '');
  });
});
