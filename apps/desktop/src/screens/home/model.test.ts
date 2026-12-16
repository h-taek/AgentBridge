import { describe, expect, it } from 'vitest';
import type { Board } from '@agentbridge/ui/protocol';
import { toBoardWindows } from './model';

describe('toBoardWindows', () => {
  it('돌지 않는 세션은 닫힌 카드이고 상태는 쉼이다(돌 때만 core가 준 상태를 쓴다)', () => {
    const board: Board = {
      groups: [
        {
          workspaceId: 'w1',
          title: 'repo',
          workspacePath: '/repo',
          open: true,
          cards: [
            { sessionId: 'a', harness: 'claude', title: 'A', running: true, activity: 'running', lastActivityAt: 't1', hidden: false },
            { sessionId: 'b', harness: 'codex', title: 'B', running: false, activity: 'done', lastActivityAt: 't2', hidden: true },
          ],
        },
      ],
    };
    const out = toBoardWindows(board, 99, (iso, now) => `${iso}@${now}`);
    expect(out).toEqual([
      {
        workspaceId: 'w1',
        title: 'repo',
        cards: [
          { sessionId: 'a', name: 'A', model: 'claude', activity: 'running', closed: false, hidden: false, timeAgo: 't1@99' },
          { sessionId: 'b', name: 'B', model: 'codex', activity: 'idle', closed: true, hidden: true, timeAgo: 't2@99' },
        ],
      },
    ]);
  });
});
