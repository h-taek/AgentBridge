// 패널 상태: 다시 읽기 묶기, Graph 다시 읽는 때, 펼친 커밋 파일 캐시, 감시 걸기·풀기 순서.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { GitStatus } from './api';

const api = vi.hoisted(() => ({
  gitStatus: vi.fn(),
  gitGraph: vi.fn(),
  gitCommitFiles: vi.fn(),
  gitWatchSet: vi.fn(async (_cwd: string | null) => undefined),
  onGitChanged: vi.fn(() => () => {}),
  isNotRepo: (e: unknown) => (e as { kind?: string } | null)?.kind === 'invalid',
}));
vi.mock('./api', () => api);
vi.mock('../files/api', () => ({ onFsChanges: () => () => {} }));

const status = (oid: string, extra: Partial<GitStatus> = {}): GitStatus => ({
  root: '/r',
  branch: { head: 'main', oid, upstream: null, ahead: 0, behind: 0 },
  staged: [],
  changes: [],
  operation: null,
  conflicts: 0,
  ...extra,
});
const flush = () => new Promise((r) => setTimeout(r, 0));

async function load() {
  vi.resetModules();
  return import('./model');
}

beforeEach(() => {
  for (const f of [api.gitStatus, api.gitGraph, api.gitCommitFiles, api.gitWatchSet]) f.mockReset();
  api.gitWatchSet.mockResolvedValue(undefined);
  api.gitGraph.mockResolvedValue({ commits: [], hasMore: false });
});

describe('refresh', () => {
  // 잡는 결함: 읽는 도중 들어온 요청마다 git을 따로 돌리면 파일을 저장할 때마다 상태 읽기가 겹쳐 쌓인다. 끝난 뒤 한 번만 더 읽는다.
  it('folds requests made while reading into one more read', async () => {
    const m = await load();
    let release!: () => void;
    api.gitStatus.mockImplementationOnce(() => new Promise((res) => (release = () => res(status('a')))));
    api.gitStatus.mockResolvedValue(status('a'));
    const h = m.handleFor('/r', '/r');
    void h.refresh();
    void h.refresh();
    void h.refresh();
    expect(api.gitStatus).toHaveBeenCalledTimes(1);
    release();
    await flush();
    await flush();
    expect(api.gitStatus).toHaveBeenCalledTimes(2);
  });

  // 잡는 결함: 상태를 읽을 때마다 Graph(git log)까지 다시 읽으면 파일 변경이 잦은 동안 계속 느려진다.
  it('re-reads the graph only when HEAD, upstream or ahead/behind changed', async () => {
    const m = await load();
    api.gitStatus.mockResolvedValue(status('a'));
    const h = m.handleFor('/r', '/r');
    h.wantGraph(true);
    await h.refresh();
    await h.refresh();
    expect(api.gitGraph).toHaveBeenCalledTimes(1);
    api.gitStatus.mockResolvedValue(status('b'));
    await h.refresh();
    expect(api.gitGraph).toHaveBeenCalledTimes(2);
    api.gitStatus.mockResolvedValue(status('b', { changes: [{ path: 'x', status: 'M' }] }));
    await h.refresh();
    expect(api.gitGraph).toHaveBeenCalledTimes(2);
    expect(h.count()).toBe(1);
  });

  // 잡는 결함: 파일 패널의 git 표시나 머리 수만 쓰는데 매번 git log를 돌리면 파일 변경이 잦은 폴더가 느려진다.
  it('does not read the graph until a graph view wants it, then reads what it missed', async () => {
    const m = await load();
    api.gitStatus.mockResolvedValue(status('a'));
    const h = m.handleFor('/r', '/r');
    await h.refresh();
    expect(api.gitGraph).not.toHaveBeenCalled();
    h.wantGraph(true);
    await flush();
    expect(api.gitGraph).toHaveBeenCalledTimes(1);
    h.wantGraph(false);
    api.gitStatus.mockResolvedValue(status('b'));
    await h.refresh();
    expect(api.gitGraph).toHaveBeenCalledTimes(1);
    h.wantGraph(true);
    await flush();
    expect(api.gitGraph).toHaveBeenCalledTimes(2);
  });

  it('reports a non-repository folder as an error with no stale status', async () => {
    const m = await load();
    api.gitStatus.mockResolvedValueOnce(status('a'));
    const h = m.handleFor('/r', '/r');
    await h.refresh();
    api.gitStatus.mockRejectedValue(Object.assign(new Error('x'), { kind: 'invalid', data: { reason: 'not-a-repo' } }));
    await h.refresh();
    expect(h.view.status).toBeNull();
    expect(h.count()).toBe(0);
  });
});

describe('expanded commit files', () => {
  it('reads a commit once, collapses on the second click and drops a commit that left the graph', async () => {
    const m = await load();
    api.gitStatus.mockResolvedValue(status('a'));
    api.gitGraph.mockResolvedValue({ commits: [{ sha: 'c1', shortSha: 'c1', parents: [], subject: 's', refs: [] }], hasMore: false });
    api.gitCommitFiles.mockResolvedValue([{ path: 'a', status: 'M' }]);
    const h = m.handleFor('/r', '/r');
    h.wantGraph(true);
    await h.refresh();
    await h.toggleCommit('c1');
    expect(h.view.expanded).toBe('c1');
    await h.toggleCommit('c1');
    expect(h.view.expanded).toBeNull();
    await h.toggleCommit('c1');
    expect(api.gitCommitFiles).toHaveBeenCalledTimes(1);
    // 고쳐 쓴 커밋으로 목록에서 사라지면 펼침이 풀린다.
    api.gitStatus.mockResolvedValue(status('b'));
    api.gitGraph.mockResolvedValue({ commits: [{ sha: 'c2', shortSha: 'c2', parents: [], subject: 's', refs: [] }], hasMore: false });
    await h.refresh();
    expect(h.view.expanded).toBeNull();
  });
});

describe('watch', () => {
  // 잡는 결함: 폴더를 바꿀 때 앞 패널의 풀기가 새 폴더의 감시를 풀어 버리면 패널이 갱신되지 않는다.
  it('does not let the old folder release the watch of the new one', async () => {
    const m = await load();
    m.watch('/a');
    m.watch('/b', true);
    m.unwatch('/a');
    await flush();
    await flush();
    expect(api.gitWatchSet.mock.calls).toEqual([['/a', false], ['/b', true]]);
    m.unwatch('/b');
    await flush();
    expect(api.gitWatchSet.mock.calls.at(-1)?.[0]).toBeNull();
  });

  // 잡는 결함: 열린 워크스페이스 뿌리 안 폴더까지 작업 트리를 따로 감시하면 D4 감시와 겹쳐 같은 변경을 두 번 읽고,
  // 뿌리 밖(격리 서브의 worktree)을 안 보면 에이전트가 고친 파일이 패널에 안 뜬다.
  it('asks for work tree watching only for folders outside the workspace roots', async () => {
    const m = await load();
    const roots = ['/ws', '/extra'];
    expect(m.coveredByFileWatch('/ws', roots)).toBe(true);
    expect(m.coveredByFileWatch('/ws/sub', roots)).toBe(true);
    expect(m.coveredByFileWatch('/extra', roots)).toBe(true);
    expect(m.coveredByFileWatch('/ws-trees/sub', roots)).toBe(false);
    expect(m.coveredByFileWatch('/Users/me/agentbridge/trees/sub', roots)).toBe(false);
  });
});
