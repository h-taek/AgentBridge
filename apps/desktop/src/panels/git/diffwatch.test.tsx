// 열린 diff 탭이 저장소 감시를 잡고 놓는지(tabs/diff/Body.tsx ↔ git/watcher.ts). git·core·Tauri는 가짜다.
import { render } from 'solid-js/web';
import { describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({
  gitWatchSet: vi.fn(async (_items: unknown[]) => undefined),
  state: { workspaces: [{ path: '/ws', workspaceId: 'w', title: 'ws', focusGroupId: 'g', layout: { group: 'g' }, groups: { g: { id: 'g', tabs: [], activeTabId: null } } }] as unknown[], sessions: {} as Record<string, unknown[]> },
}));
vi.mock('./api', () => ({
  gitWatchSet: m.gitWatchSet,
  gitFileVersions: async () => ({ root: '/ws', old: 'a\n', new: 'b\n' }),
  onGitChanged: () => () => undefined,
}));
vi.mock('../files/api', () => ({ onFsChanges: () => () => undefined }));
vi.mock('../files/roots', () => ({ rootsOf: (p: string) => [p] }));
vi.mock('../../core/client', () => ({
  request: async () => [],
  on: () => () => undefined,
  onReady: () => () => undefined,
  onWorkspaces: () => () => undefined,
  setWorkspaces: async () => ({ workspaces: [] }),
}));
vi.mock('../../overlays', () => ({ toast: async () => null, openPopover: () => () => undefined }));
vi.mock('../../state/store', () => ({ state: m.state, errorText: (e: unknown) => String(e) }));

const { DiffBody } = await import('../../tabs/diff/Body');
const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};
const mount = (data: unknown) => {
  const host = document.createElement('div');
  document.body.append(host);
  return render(() => <DiffBody tab={{ id: 'd', kind: 'diff', title: 'a', data } as never} visible focused />, host);
};

describe('diff tab watch', () => {
  // 잡는 결함: Git 패널에 묶인 감시만 있으면 파일 패널을 보는 동안 외부 스테이징·커밋이 열린 staged diff 탭에 반영되지 않는다.
  it('holds the repository watch while a staged or worktree diff is open and lets go when it closes', async () => {
    const dispose = mount({ source: 'staged', cwd: '/ws', path: 'a.ts' });
    await settle();
    expect(m.gitWatchSet).toHaveBeenLastCalledWith([{ cwd: '/ws', workTree: false }], '');
    dispose();
    await settle();
    expect(m.gitWatchSet).toHaveBeenLastCalledWith([], '');
  });

  it('holds no watch for a commit diff, which never changes', async () => {
    m.gitWatchSet.mockClear();
    const dispose = mount({ source: 'commit', cwd: '/ws', path: 'a.ts', sha: 'abc' });
    await settle();
    expect(m.gitWatchSet).not.toHaveBeenCalled();
    dispose();
  });

  it('asks for the work tree too when the diff belongs to a folder outside the open workspaces', async () => {
    const dispose = mount({ source: 'worktree', cwd: '/trees/sub', path: 'a.ts' });
    await settle();
    expect(m.gitWatchSet).toHaveBeenLastCalledWith([{ cwd: '/trees/sub', workTree: true }], '');
    dispose();
  });
});
