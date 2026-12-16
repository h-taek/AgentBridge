import { describe, expect, it, vi } from 'vitest';
import type { Board } from '@agentbridge/ui/protocol';
import { handleBoardPost, type HomeDeps } from './actions';

const board: Board = {
  groups: [
    {
      workspaceId: 'w1',
      title: 'repo',
      workspacePath: '/repo',
      open: true,
      cards: [{ sessionId: 's1', harness: 'claude', title: 'T', running: true, activity: 'idle', lastActivityAt: 'x', hidden: false }],
    },
  ],
};

function setup(over: Partial<HomeDeps> = {}) {
  const log: string[] = [];
  const deps: HomeDeps = {
    board: () => board,
    request: {
      open: vi.fn(async (id) => void log.push(`open ${id}`)),
      setHidden: vi.fn(async () => undefined),
      renameSession: vi.fn(async () => undefined),
      renameWorkspace: vi.fn(async () => undefined),
    },
    hasWorkspace: () => true,
    openWorkspace: (p) => void log.push(`openWorkspace ${p}`),
    workspaceReady: async () => true,
    restore: vi.fn(),
    fail: vi.fn(),
    ...over,
  };
  return { deps, log };
}

const settle = () => new Promise((r) => setTimeout(r, 0));

describe('카드 누르기', () => {
  it('앱이 열지 않은 워크스페이스의 카드는 워크스페이스를 먼저 열고 준비된 뒤 board.open을 보낸다', async () => {
    const { deps, log } = setup({ hasWorkspace: () => false });
    handleBoardPost(deps, { type: 'open', workspaceId: 'w1', sessionId: 's1' });
    await settle();
    expect(log).toEqual(['openWorkspace /repo', 'open s1']);
  });

  it('이미 연 워크스페이스는 다시 열지 않는다', async () => {
    const { deps, log } = setup();
    handleBoardPost(deps, { type: 'open', workspaceId: 'w1', sessionId: 's1' });
    await settle();
    expect(log).toEqual(['open s1']);
  });

  it('워크스페이스가 열리지 못하면(막힌 폴더·시한) board.open을 보내지 않는다', async () => {
    const { deps, log } = setup({ hasWorkspace: () => false, workspaceReady: async () => false });
    handleBoardPost(deps, { type: 'open', workspaceId: 'w1', sessionId: 's1' });
    await settle();
    expect(log).toEqual(['openWorkspace /repo']);
  });

  it('지금 판에 없는 카드는 아무것도 하지 않는다', async () => {
    const { deps, log } = setup();
    handleBoardPost(deps, { type: 'open', workspaceId: 'w1', sessionId: 'gone' });
    handleBoardPost(deps, { type: 'open', workspaceId: 'wX', sessionId: 's1' });
    await settle();
    expect(log).toEqual([]);
  });
});

describe('판을 바꾸는 요청', () => {
  it('숨기기·이름 고치기는 core 요청 모양(세션 id 목록, title)으로 간다', async () => {
    const { deps } = setup();
    handleBoardPost(deps, { type: 'hide', hidden: true, cards: [{ workspaceId: 'w1', sessionId: 's1' }, { workspaceId: 'w2', sessionId: 's2' }] });
    handleBoardPost(deps, { type: 'renameSession', workspaceId: 'w1', sessionId: 's1', name: '새' });
    handleBoardPost(deps, { type: 'renameWorkspace', workspaceId: 'w1', name: 'proj' });
    await settle();
    expect(deps.request.setHidden).toHaveBeenCalledWith(['s1', 's2'], true);
    expect(deps.request.renameSession).toHaveBeenCalledWith('s1', '새');
    expect(deps.request.renameWorkspace).toHaveBeenCalledWith('w1', 'proj');
  });

  it('요청이 실패하면 알리고 마지막으로 받은 판을 바로 다시 그려 보드가 먼저 바꿔 그린 것을 되돌린다', async () => {
    const boom = new Error('boom');
    const { deps } = setup({
      request: {
        open: async () => undefined,
        setHidden: async () => {
          throw boom;
        },
        renameSession: async () => undefined,
        renameWorkspace: async () => undefined,
      },
    });
    handleBoardPost(deps, { type: 'hide', hidden: true, cards: [{ workspaceId: 'w1', sessionId: 's1' }] });
    await settle();
    expect(deps.fail).toHaveBeenCalledWith(boom);
    expect(deps.restore).toHaveBeenCalledTimes(1);
  });
});
