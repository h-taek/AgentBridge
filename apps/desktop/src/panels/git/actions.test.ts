// 패널의 조작: 브랜치 옮기기 갈래, 커밋 방식의 입력 검사와 실패 처리, 푸시를 켜는 조건, 에이전트에게 커밋 메시지 맡기기.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { SessionListItem } from '@agentbridge/ui/protocol';
import type { GitStatus } from './api';
import type { GitHandle } from './model';

const api = vi.hoisted(() => ({
  gitStatus: vi.fn(),
  gitSwitch: vi.fn(async () => undefined),
  gitCommit: vi.fn(async () => ({ sha: 'abc' })),
  gitStage: vi.fn(async () => undefined),
  gitUnstage: vi.fn(async () => undefined),
  gitPush: vi.fn(async () => undefined),
}));
const toast = vi.hoisted(() => vi.fn(async () => null));
const request = vi.hoisted(() => vi.fn(async (method: string): Promise<unknown> => (method === 'session.list' ? [] : null)));
vi.mock('./api', () => api);
vi.mock('../../overlays', () => ({ toast, openMenu: async () => null, openPopover: () => () => {}, confirm: async () => null }));
vi.mock('../../core/client', () => ({
  conn: () => ({ epoch: 1, state: 'ready' }),
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
  request,
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
}));
vi.mock('../../app_store/api', () => ({ readAppSettings: async () => ({}), readWindowState: async () => null, writeWindowState: async () => {} }));

const flush = () => new Promise((r) => setTimeout(r, 0));
const clean = (over: Partial<GitStatus> = {}): GitStatus => ({
  root: '/ws',
  prefix: '',
  branch: { head: 'main', oid: 'abc', upstream: null, ahead: 0, behind: 0 },
  staged: [],
  changes: [],
  operation: null,
  conflicts: 0,
  ignored: [],
  ...over,
});
const staged = [{ path: 'a.txt', status: 'M' as const }];

function fakeHandle(status: GitStatus | null, message = ''): GitHandle & { _msg: () => string } {
  const view = { status, message, busy: false } as GitHandle['view'];
  return {
    cwd: '/ws',
    workspacePath: '/ws',
    view,
    count: () => 0,
    refresh: vi.fn(async () => undefined),
    reloadGraph: async () => undefined,
    wantGraph: () => undefined,
    loadMore: async () => undefined,
    toggleCommit: async () => undefined,
    setMessage: (t: string) => {
      view.message = t;
    },
    setBusy: (on: boolean) => {
      view.busy = on;
    },
    _msg: () => view.message,
  };
}

async function load() {
  vi.resetModules();
  const store = await import('../../state/store');
  const actions = await import('./actions');
  return { store, actions };
}

beforeEach(() => {
  for (const f of Object.values(api)) f.mockClear();
  toast.mockClear();
  request.mockClear();
});

describe('switchTo', () => {
  // 잡는 결함: 다른 worktree에 걸린 브랜치를 git switch하면 git이 거절해 오류만 뜬다 — 그 워크스페이스를 열어야 한다.
  it('opens the other workspace instead of switching when the branch is checked out in another worktree', async () => {
    const { store, actions } = await load();
    const ok = await actions.switchTo(fakeHandle(clean()), { kind: 'local', name: 'feat', worktree: '/trees/feat' });
    expect(ok).toBe(true);
    expect(store.state.workspaces.map((w) => w.path)).toContain('/trees/feat');
    expect(store.state.focusPath).toBe('/trees/feat');
    expect(api.gitSwitch).not.toHaveBeenCalled();
    expect(api.gitStatus).not.toHaveBeenCalled();
  });

  // 잡는 결함: 막는 조건이 있는데도 옮겨 버리거나, 막은 이유를 안 보인다.
  it('refuses to move to a local or remote branch when changes exist and shows the reason', async () => {
    const { actions } = await load();
    api.gitStatus.mockResolvedValue(clean({ changes: staged }));
    for (const kind of ['local', 'remote'] as const) {
      expect(await actions.switchTo(fakeHandle(clean()), { kind, name: 'x' })).toBe(false);
    }
    expect(api.gitSwitch).not.toHaveBeenCalled();
    expect(toast).toHaveBeenCalledTimes(2);
  });

  // 결정: 새 브랜치는 파일이 바뀌지 않으므로 변경이 있어도 만든다(VS Code와 같다).
  it('creates a new branch even with uncommitted changes, without asking git for status', async () => {
    const { actions } = await load();
    api.gitStatus.mockResolvedValue(clean({ changes: staged }));
    expect(await actions.switchTo(fakeHandle(clean()), { kind: 'new', name: 'topic' })).toBe(true);
    expect(api.gitSwitch).toHaveBeenCalledWith('/ws', 'new', 'topic');
    expect(api.gitStatus).not.toHaveBeenCalled();
  });

  it('moves when clean, then re-reads the panel', async () => {
    const { actions } = await load();
    api.gitStatus.mockResolvedValue(clean());
    const h = fakeHandle(clean());
    expect(await actions.switchTo(h, { kind: 'remote', name: 'origin/x' })).toBe(true);
    expect(api.gitSwitch).toHaveBeenCalledWith('/ws', 'remote', 'origin/x');
    expect(h.refresh).toHaveBeenCalled();
  });
});

describe('commit', () => {
  // 잡는 결함: 빈 메시지로 커밋을 시도하면 git 오류만 뜨고, 스테이징이 없을 때 눌러도 호출이 나간다.
  it('does nothing without staged changes, and warns on an empty message for non-amend modes only', async () => {
    const { actions } = await load();
    await actions.commit(fakeHandle(clean(), 'msg'), 'commit');
    expect(api.gitCommit).not.toHaveBeenCalled();
    const h = fakeHandle(clean({ staged }), '   ');
    await actions.commit(h, 'commit-push');
    expect(api.gitCommit).not.toHaveBeenCalled();
    expect(toast).toHaveBeenCalledTimes(1);
    await actions.commit(h, 'amend');
    expect(api.gitCommit).toHaveBeenCalledWith('/ws', '   ', 'amend');
  });

  it('clears the message after a successful commit', async () => {
    const { actions } = await load();
    const h = fakeHandle(clean({ staged }), 'fix: x');
    await actions.commit(h, 'commit');
    expect(api.gitCommit).toHaveBeenCalledWith('/ws', 'fix: x', 'commit');
    expect(h._msg()).toBe('');
    expect(h.view.busy).toBe(false);
  });

  // 잡는 결함: 푸시가 실패했을 때 커밋은 이미 됐는데 메시지를 남겨 두면 같은 커밋을 또 만들게 된다. 커밋 자체가 실패하면 글은 남아야 한다.
  it('keeps the message when the commit itself fails but clears it when only a later step fails', async () => {
    const { actions } = await load();
    // 모듈을 다시 불러온 뒤의 클래스여야 `instanceof`가 맞는다.
    const { AppError } = await import('../../invoke');
    api.gitCommit.mockRejectedValueOnce(new AppError('io', 'lint failed', { step: 'commit', committed: false }));
    const a = fakeHandle(clean({ staged }), 'keep me');
    await actions.commit(a, 'commit');
    expect(a._msg()).toBe('keep me');
    api.gitCommit.mockRejectedValueOnce(new AppError('io', 'rejected', { step: 'push', committed: true }));
    const b = fakeHandle(clean({ staged }), 'already committed');
    await actions.commit(b, 'commit-push');
    expect(b._msg()).toBe('');
    expect(b.refresh).toHaveBeenCalled();
  });
});

describe('stage paths', () => {
  // 잡는 결함: 이름이 바뀐 파일의 스테이징 취소가 새 경로만 되돌리면 옛 경로 삭제가 인덱스에 남는다.
  it('includes the old path of a renamed file', async () => {
    const { actions } = await load();
    expect(actions.pathsOf({ path: 'new.rs', origPath: 'old.rs', status: 'R' })).toEqual(['new.rs', 'old.rs']);
    expect(actions.pathsOf({ path: 'a.rs', status: 'M' })).toEqual(['a.rs']);
  });
});

describe('askAgentForMessage', () => {
  const item = (over: Partial<SessionListItem> = {}): SessionListItem => ({
    sessionId: 's1',
    model: 'claude',
    modelSessionId: null,
    createdAt: '2026-12-01T00:00:00Z',
    closedAt: null,
    running: true,
    activity: 'idle',
    cwd: '/ws',
    viewers: 0,
    title: 'refactor',
    ...over,
  });
  async function focus(sessions: SessionListItem[], withTab: boolean) {
    const { store, actions } = await load();
    request.mockImplementation(async (m: string) => (m === 'session.list' ? sessions : null));
    store.openWorkspace('/ws');
    await flush();
    await store.refreshSessions('/ws');
    await flush();
    if (withTab) store.openTab('/ws', { id: 't1', kind: 'session', title: 'x', data: { sessionId: 's1' } }, { focus: true });
    return actions;
  }

  it('sends the exact request text to the focused running session', async () => {
    const a = await focus([item()], true);
    await a.askAgentForMessage('/ws');
    expect(request).toHaveBeenCalledWith('session.sendPrompt', {
      sessionId: 's1',
      text: '지금 스테이징된 변경으로 커밋 메시지 한 개를 써서 답의 마지막 줄에 적어라',
    });
  });

  // 잡는 결함: 터미널(셸)에 보내면 문장이 셸 명령으로 실행된다. 끝난 세션이나 초점 세션이 없을 때도 보내지 않는다.
  it('does not send to a terminal, a finished session or when no session has focus', async () => {
    const shell = await focus([item({ model: null, kind: 'shell' })], true);
    await shell.askAgentForMessage('/ws');
    const ended = await focus([item({ running: false })], true);
    await ended.askAgentForMessage('/ws');
    const none = await focus([item()], false);
    await none.askAgentForMessage('/ws');
    expect(request.mock.calls.filter((c) => c[0] === 'session.sendPrompt')).toHaveLength(0);
    expect(toast).toHaveBeenCalledTimes(3);
  });
});

describe('push', () => {
  // 잡는 결함: 올릴 커밋이 없는데 푸시를 켜 두거나(아무 일 없이 원격만 부른다), 분리된 HEAD에서 켜거나, 원격 짝이 없는 새 브랜치에서
  // 꺼 버려 처음 올릴 길이 없다(spec/02 6.6절).
  it('is on only for a branch with commits to send or no remote pair yet', async () => {
    const { actions } = await load();
    const on = (branch: Partial<GitStatus['branch']>) =>
      actions.canPush(fakeHandle(clean({ branch: { ...clean().branch, ...branch } })));
    expect(on({ upstream: 'origin/main', ahead: 2 })).toBe(true);
    expect(on({ upstream: 'origin/main', ahead: 0 })).toBe(false);
    expect(on({ upstream: null })).toBe(true);
    expect(on({ head: null, upstream: null })).toBe(false);
    const busy = fakeHandle(clean());
    busy.setBusy(true);
    expect(actions.canPush(busy)).toBe(false);
  });
});
