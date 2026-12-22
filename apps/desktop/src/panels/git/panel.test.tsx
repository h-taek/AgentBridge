// Git 패널 몸: 스테이징 단추, 커밋 단추 꺼짐, 파일을 누르면 diff 탭, Graph에서 커밋을 펼치기. git 백엔드·오버레이·core는 가짜다.
import { render } from 'solid-js/web';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Change, GitStatus } from './api';

const api = vi.hoisted(() => ({
  gitStatus: vi.fn(),
  gitGraph: vi.fn(),
  gitCommitFiles: vi.fn(),
  gitStage: vi.fn(async () => undefined),
  gitUnstage: vi.fn(async () => undefined),
  gitCommit: vi.fn(async () => ({ sha: 'x' })),
  gitSwitch: vi.fn(async () => undefined),
  gitBranches: vi.fn(),
  gitWatchSet: vi.fn(async () => undefined),
  onGitChanged: vi.fn(() => () => {}),
  isNotRepo: (e: unknown) => (e as { reason?: string } | null)?.reason === 'not-a-repo',
}));
const menu = vi.hoisted(() => ({ pick: null as string | null }));
const toast = vi.hoisted(() => vi.fn(async () => null));
vi.mock('./api', () => api);
vi.mock('../files/api', () => ({ onFsChanges: () => () => {} }));
vi.mock('../files/roots', () => ({ rootsOf: (p: string) => [p] }));
vi.mock('../../overlays', () => ({
  toast,
  openMenu: async () => menu.pick,
  openPopover: () => () => {},
  confirm: async () => null,
}));
vi.mock('../../core/client', () => ({
  conn: () => ({ epoch: 1, state: 'ready' }),
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
  request: async () => [],
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
}));
vi.mock('../../app_store/api', () => ({ readAppSettings: async () => ({}), readWindowState: async () => null, writeWindowState: async () => {} }));

const flush = async () => {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
};
const status = (over: Partial<GitStatus> = {}): GitStatus => ({
  root: '/ws',
  prefix: '',
  branch: { head: 'main', oid: 'c1', upstream: null, ahead: 0, behind: 0 },
  staged: [],
  changes: [],
  operation: null,
  conflicts: 0,
  ignored: [],
  ...over,
});
const commit = (sha: string, parents: string[]) => ({ sha, shortSha: sha, parents, subject: `msg ${sha}`, refs: [] });

async function mount(
  s: GitStatus | Error,
  graph = { commits: [] as ReturnType<typeof commit>[], hasMore: false },
  cwd = '/ws',
) {
  vi.resetModules();
  if (s instanceof Error) api.gitStatus.mockRejectedValue(s);
  else api.gitStatus.mockResolvedValue(s);
  api.gitGraph.mockResolvedValue(graph);
  const store = await import('../../state/store');
  const { GitBody } = await import('./Panel');
  store.openWorkspace('/ws');
  await flush();
  const root = document.createElement('div');
  document.body.appendChild(root);
  const dispose = render(() => <GitBody workspacePath="/ws" cwd={cwd} />, root);
  await flush();
  const q = <T extends HTMLElement = HTMLElement>(sel: string) => root.querySelector<T>(sel);
  const qa = (sel: string) => [...root.querySelectorAll<HTMLElement>(sel)];
  const diffTabs = () =>
    store.state.workspaces.flatMap((w) => Object.values(w.groups).flatMap((g) => g.tabs.filter((t) => t.kind === 'diff').map((t) => t.data)));
  return { root, q, qa, store, diffTabs, dispose };
}

const rename: Change = { path: 'new.rs', origPath: 'old.rs', status: 'R', added: 3, deleted: 1 };

beforeEach(() => {
  for (const f of Object.values(api)) if ('mockClear' in f) (f as ReturnType<typeof vi.fn>).mockClear();
  toast.mockClear();
  menu.pick = null;
});

describe('Git panel body', () => {
  // 잡는 결함: 스테이징된 변경이 없는데 커밋 단추가 켜져 있으면 눌러서 오류만 본다(spec 6.6 •1.2).
  it('turns the commit button off without staged changes and on with them', async () => {
    const off = await mount(status({ changes: [{ path: 'a', status: 'M' }] }));
    expect(off.q('[data-probe="git.commit"]')!.classList.contains('off')).toBe(true);
    off.dispose();
    const on = await mount(status({ staged: [{ path: 'a', status: 'M' }] }));
    expect(on.q('[data-probe="git.commit"]')!.classList.contains('off')).toBe(false);
    on.dispose();
  });

  it('stages and unstages single files and whole groups, renamed files with both paths', async () => {
    const m = await mount(status({ staged: [rename], changes: [{ path: 'x.txt', status: 'U' }] }));
    const staged = m.q('[data-probe="git.section.staged"]')!;
    const changes = m.q('[data-probe="git.section.changes"]')!;
    expect(staged.textContent).toContain('1');
    m.qa('[data-probe="git.file"]')[0].querySelector<HTMLElement>('.sa')!.click();
    await flush();
    expect(api.gitUnstage).toHaveBeenCalledWith('/ws', ['new.rs', 'old.rs']);
    m.qa('[data-probe="git.file"]')[1].querySelector<HTMLElement>('.sa')!.click();
    await flush();
    expect(api.gitStage).toHaveBeenCalledWith('/ws', ['x.txt']);
    changes.querySelector<HTMLElement>('.sa')!.click();
    staged.querySelector<HTMLElement>('.sa')!.click();
    await flush();
    expect(api.gitStage).toHaveBeenLastCalledWith('/ws', null);
    expect(api.gitUnstage).toHaveBeenLastCalledWith('/ws', null);
    // 단추를 눌러도 diff 탭은 열리지 않는다(줄 누르기와 구분).
    expect(m.diffTabs()).toEqual([]);
    m.dispose();
  });

  it('opens a diff tab per source when a file row is clicked', async () => {
    const m = await mount(status({ staged: [{ path: 's.rs', status: 'M' }], changes: [{ path: 'w.rs', status: 'M' }] }));
    const rows = m.qa('[data-probe="git.file"]');
    rows[0].click();
    rows[1].click();
    await flush();
    expect(m.diffTabs()).toEqual([
      { source: 'staged', cwd: '/ws', path: 's.rs' },
      { source: 'worktree', cwd: '/ws', path: 'w.rs' },
    ]);
    m.dispose();
  });

  it('commits with the chosen mode from the dropdown menu', async () => {
    const m = await mount(status({ staged: [{ path: 'a', status: 'M' }] }));
    const msg = m.q<HTMLTextAreaElement>('[data-probe="git.msg"]')!;
    msg.value = 'feat: x';
    msg.dispatchEvent(new InputEvent('input', { bubbles: true }));
    menu.pick = 'commit-sync';
    m.q('[data-probe="git.commit.modes"]')!.click();
    await flush();
    expect(api.gitCommit).toHaveBeenCalledWith('/ws', 'feat: x', 'commit-sync');
    m.dispose();
  });

  // 잡는 결함: 격리 서브 worktree를 보는데 작업 파일 감시를 안 걸면 에이전트가 고친 파일이 패널에 안 뜬다.
  it('watches the work tree too only when the viewed folder is outside the workspace roots', async () => {
    const inside = await mount(status());
    expect(api.gitWatchSet).toHaveBeenLastCalledWith([{ cwd: '/ws', workTree: false }], '');
    inside.dispose();
    const sub = await mount(status(), undefined, '/trees/sub');
    expect(api.gitWatchSet).toHaveBeenLastCalledWith([{ cwd: '/trees/sub', workTree: true }], '');
    sub.dispose();
  });

  it('shows a plain notice instead of the panel for a folder that is not a repository', async () => {
    const e = Object.assign(new Error('Git 저장소가 아니다'), { kind: 'invalid', reason: 'not-a-repo', data: { reason: 'not-a-repo' } });
    const m = await mount(e);
    expect(m.q('[data-probe="git.state"]')).not.toBeNull();
    expect(m.q('[data-probe="git.commit"]')).toBeNull();
    m.dispose();
  });
});

describe('Graph in the panel', () => {
  const files = (n: number): Change[] => Array.from({ length: n }, (_, i) => ({ path: `d/f${i}.ts`, status: 'M' as const, added: 1, deleted: 0 }));

  // 잡는 결함: 파일이 많은 커밋을 펼치면 패널이 끝없이 길어진다(목업 05: 8개 뒤 '… N개 파일 더').
  it('expands a commit into its files, eight first, the rest behind the "more" row', async () => {
    api.gitCommitFiles.mockResolvedValue(files(11));
    const m = await mount(status(), { commits: [commit('c1', ['c0']), commit('c0', [])], hasMore: false });
    m.qa('[data-probe="git.graph.commit"]')[0].click();
    await flush();
    expect(api.gitCommitFiles).toHaveBeenCalledWith('/ws', 'c1');
    expect(m.qa('[data-probe="git.graph.file"]')).toHaveLength(8);
    const more = m.q('[data-probe="git.graph.more"]')!;
    expect(more.textContent).toContain('3');
    more.click();
    await flush();
    expect(m.qa('[data-probe="git.graph.file"]')).toHaveLength(11);
    m.qa('[data-probe="git.graph.file"]')[2].click();
    await flush();
    expect(m.diffTabs()).toEqual([{ source: 'commit', cwd: '/ws', path: 'd/f2.ts', sha: 'c1' }]);
    m.dispose();
  });

  // 잡는 결함: 목록 끝까지 스크롤해도 다음 묶음을 읽지 않거나, 다 읽은 뒤에도 끝 표시가 남아 계속 읽는다.
  it('loads the next page when the end of the graph scrolls into view', async () => {
    let seen: ((entries: { isIntersecting: boolean }[]) => void) | undefined;
    vi.stubGlobal(
      'IntersectionObserver',
      class {
        constructor(cb: (entries: { isIntersecting: boolean }[]) => void) {
          seen = cb;
        }
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    const m = await mount(status(), { commits: [commit('c1', ['c0'])], hasMore: true });
    api.gitGraph.mockResolvedValue({ commits: [commit('c0', [])], hasMore: false });
    seen!([{ isIntersecting: true }]);
    await flush();
    vi.unstubAllGlobals();
    expect(api.gitGraph).toHaveBeenLastCalledWith('/ws', 1, 50);
    expect(m.qa('[data-probe="git.graph.commit"]')).toHaveLength(2);
    expect(m.q('[data-probe="git.graph.loadmore"]')).toBeNull();
    m.dispose();
  });
});
