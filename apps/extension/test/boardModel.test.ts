// 보드 판 변환 — 어느 세션이 카드가 되고 어떤 순서인지는 core의 board.get이 정하고(Rust 시험), 화면은 받은 판을
// 웹뷰 모양으로 옮긴다. 여기서는 그 옮김의 판정(닫힘·활동·이 창·경과 시간)만 본다.
import { strict as assert } from 'assert';
import type { Board } from '@agentbridge/ui/protocol';
import { toBoardWindows } from '../src/views/boardModel';

const NOW = Date.parse('2026-09-08T12:00:00Z');
const ago = (ms: number): string => new Date(NOW - ms).toISOString();

const board: Board = {
  groups: [
    {
      workspaceId: 'w1', title: 'repo', workspacePath: '/repo', open: true,
      cards: [
        { sessionId: 'a', harness: 'claude', title: 'main', running: true, activity: 'running', lastActivityAt: ago(5 * 60_000), hidden: false },
        { sessionId: 'b', harness: 'codex', title: 'sub', parentSessionId: 'a', running: false, activity: 'done', lastActivityAt: ago(3 * 3_600_000), hidden: true },
      ],
    },
    { workspaceId: 'w2', title: 'other', workspacePath: '/other', open: false, cards: [] },
  ],
};

describe('boardModel.toBoardWindows', () => {
  const out = toBoardWindows(board, 'w1', NOW);

  it('묶음 순서와 카드 순서를 그대로 둔다', () => {
    assert.deepEqual(out.map((w) => w.workspaceId), ['w1', 'w2']);
    assert.deepEqual(out[0].cards.map((c) => c.sessionId), ['a', 'b']);
  });

  it('돌지 않는 카드는 닫힌 카드이고 상태를 idle로 접는다', () => {
    assert.equal(out[0].cards[0].closed, false);
    assert.equal(out[0].cards[0].activity, 'running');
    assert.equal(out[0].cards[1].closed, true);
    assert.equal(out[0].cards[1].activity, 'idle');
  });

  it('카드 필드: 이름·하니스·숨김·경과 시간', () => {
    assert.deepEqual(out[0].cards[1], {
      sessionId: 'b', name: 'sub', model: 'codex', activity: 'idle', closed: true, hidden: true, timeAgo: '3h ago',
    });
  });

  it('isThisWindow는 이 창이 연 워크스페이스일 때만 참이다', () => {
    assert.deepEqual(out.map((w) => w.isThisWindow), [true, false]);
    assert.equal(toBoardWindows(board, undefined, NOW).some((w) => w.isThisWindow), false);
  });
});
