import { strict as assert } from 'assert';
import type { SessionActivity } from '@agentbridge/core';
import type { SessionMeta } from '../src/core/sessionRegistry';
import { buildBoard, BOARD_CLOSED_WINDOW_MS, BOARD_LAST_CARD_WINDOW_MS, type BoardWindowInput } from '../src/views/boardModel';

const NOW = Date.parse('2026-12-01T12:00:00Z');

function sess(id: string, over: Partial<SessionMeta> = {}): SessionMeta {
  return {
    sessionId: id,
    workspaceId: 'w',
    model: 'claude',
    name: id,
    createdAt: '2026-12-01T11:00:00Z',
    lastActiveAt: '2026-12-01T11:55:00Z',
    active: true,
    ...over,
  };
}

function win(id: string, sessions: SessionMeta[], over: Partial<BoardWindowInput> = {}): BoardWindowInput {
  return { workspaceId: id, title: id, workspacePath: `/p/${id}`, pids: [100], openedAt: 1, sessions, ...over };
}

function build(
  windows: BoardWindowInput[],
  opts: { owner?: (w: string, s: string) => number | undefined; act?: Record<string, SessionActivity>; thisPid?: number } = {},
) {
  return buildBoard({
    windows,
    ownerPidOf: opts.owner ?? (() => 100),
    activityOf: (_w, s) => opts.act?.[s] ?? 'idle',
    sessionDirOf: (w, s) => `/store/${w}/${s}`,
    thisPid: opts.thisPid ?? 100,
    now: NOW,
  });
}

describe('boardModel', () => {
  it('창 보기는 창 표시의 폴더 경로를 싣고, 없으면(구버전 표시) workspacePath를 쓴다', () => {
    const board = build([
      win('with', [sess('a')], { folderPath: '/opened/with' }),
      win('without', [sess('b')]),
    ]);
    assert.equal(board.find((w) => w.workspaceId === 'with')!.folderPath, '/opened/with');
    assert.equal(board.find((w) => w.workspaceId === 'without')!.folderPath, '/p/without');
  });

  it('창은 openedAt 순이다', () => {
    const board = build([
      win('late', [sess('a')], { openedAt: 30 }),
      win('early', [sess('b')], { openedAt: 10 }),
      win('mid', [sess('c')], { openedAt: 20 }),
    ]);
    assert.deepEqual(board.map((d) => d.workspaceId), ['early', 'mid', 'late']);
  });

  it('창이 없는 워크스페이스는 열린 창 뒤에 최근 대화 순으로 오고, 카드는 모두 닫힌 카드다', () => {
    const iso = (msAgo: number): string => new Date(NOW - msAgo).toISOString();
    const H = 60 * 60 * 1000;
    const board = build([
      win('goneOld', [sess('a', { lastActiveAt: iso(10 * H) })], { pids: [], openedAt: undefined }),
      win('open', [sess('b')], { openedAt: 50 }),
      win('goneNew', [sess('c', { lastActiveAt: iso(1 * H) })], { pids: [], openedAt: undefined }),
      win('goneStale', [sess('d', { lastActiveAt: iso(15 * 24 * H) })], { pids: [], openedAt: undefined }),
    ]);
    assert.deepEqual(board.map((d) => d.workspaceId), ['open', 'goneNew', 'goneOld']);
    assert.deepEqual(board.slice(1).map((d) => [d.isThisWindow, d.cards[0].closed]), [[false, true], [false, true]]);
  });

  it('세션은 모두 카드가 되고, 열린 세션이면서 소유 pid가 그 워크스페이스의 살아 있는 표시 pid일 때만 열린 카드다', () => {
    const board = build(
      [
        win('w1', [sess('open'), sess('closed', { active: false }), sess('foreign'), sess('noowner')], {
          pids: [100, 101],
        }),
      ],
      { owner: (_w, s) => ({ open: 101, closed: 100, foreign: 999, noowner: undefined } as Record<string, number | undefined>)[s] },
    );
    assert.deepEqual(
      board[0].cards.map((c) => [c.sessionId, c.closed]),
      [['open', false], ['closed', true], ['foreign', true], ['noowner', true]],
    );
  });

  it('닫힌 카드는 상태를 읽지 않고 idle이다', () => {
    const board = build([win('w', [sess('a', { active: false })])], { act: { a: 'running' } });
    assert.equal(board[0].cards[0].activity, 'idle');
    assert.equal(board[0].cards[0].closed, true);
  });

  it('닫힌 메인 세션은 마지막 대화가 24시간 안일 때만 카드다', () => {
    const iso = (msAgo: number): string => new Date(NOW - msAgo).toISOString();
    const H = 60 * 60 * 1000;
    assert.equal(BOARD_CLOSED_WINDOW_MS, 24 * H);
    const board = build([
      win('w', [
        sess('recent', { active: false, lastActiveAt: iso(23 * H) }),
        sess('edge', { active: false, lastActiveAt: iso(24 * H) }),
        sess('old', { active: false, lastActiveAt: iso(25 * H) }),
        sess('openOld', { lastActiveAt: iso(30 * 24 * H) }),
      ]),
    ]);
    assert.deepEqual(board[0].cards.map((c) => c.sessionId), ['recent', 'edge', 'openOld']);
  });

  it('카드가 하나도 없는 워크스페이스는 가장 최근 닫힌 메인 세션 하나를 2주 안일 때만 남긴다', () => {
    const iso = (msAgo: number): string => new Date(NOW - msAgo).toISOString();
    const D = 24 * 60 * 60 * 1000;
    assert.equal(BOARD_LAST_CARD_WINDOW_MS, 14 * D);
    const board = build([
      // 창이 열려 있어도 같다. 서브는 최근이어도 후보가 아니다.
      win('open', [
        sess('older', { active: false, lastActiveAt: iso(5 * D) }),
        sess('latest', { active: false, lastActiveAt: iso(3 * D) }),
        sess('sub', { active: false, parentSessionId: 'latest', lastActiveAt: iso(2 * D) }),
      ]),
      win('gone', [sess('a', { lastActiveAt: iso(14 * D) })], { pids: [], openedAt: undefined }),
      win('stale', [sess('b', { lastActiveAt: iso(14 * D + 1) })], { pids: [], openedAt: undefined }),
    ]);
    assert.deepEqual(
      board.map((w) => [w.workspaceId, w.cards.map((c) => [c.sessionId, c.closed])]),
      [
        ['open', [['latest', true]]],
        ['gone', [['a', true]]],
      ],
    );
  });

  it('닫힌 서브는 최근이어도 카드가 아니고, 열린 서브는 카드다', () => {
    const board = build([
      win('w', [sess('p'), sess('closedSub', { parentSessionId: 'p', active: false }), sess('openSub', { parentSessionId: 'p' })]),
    ]);
    assert.deepEqual(board[0].cards.map((c) => c.sessionId), ['p', 'openSub']);
  });

  it('트리 순서: 자식이 부모 바로 뒤, 부모 탭이 닫혀도 자식은 그 자리에 남는다', () => {
    const sessions = [
      sess('p1'),
      sess('p2'),
      sess('c2', { parentSessionId: 'p2' }),
      sess('c1', { parentSessionId: 'p1' }),
      sess('p3', { active: false }),
      sess('c3', { parentSessionId: 'p3' }),
    ];
    const board = build([win('w', sessions)]);
    assert.deepEqual(board[0].cards.map((c) => c.sessionId), ['p1', 'c1', 'p2', 'c2', 'p3', 'c3']);
    assert.equal(board[0].cards[4].closed, true);
  });

  it('부모 카드는 자기 상태만 띠고 값은 원래 그대로다', () => {
    const sessions = [sess('p'), sess('c', { parentSessionId: 'p' })];
    const board = build([win('w', sessions)], { act: { p: 'idle', c: 'running' } });
    assert.equal(board[0].cards[0].activity, 'idle');
    assert.equal(board[0].cards[1].activity, 'running');
  });

  it('카드 필드: 이름·모델·세션 폴더·경과 시간', () => {
    const board = build([win('w', [sess('a', { name: '작업', model: 'codex' })])]);
    assert.deepEqual(board[0].cards[0], {
      sessionId: 'a',
      sessionDir: '/store/w/a',
      name: '작업',
      model: 'codex',
      activity: 'idle',
      closed: false,
      hidden: false,
      timeAgo: '5m ago',
    });
  });

  it('숨김은 카드를 고른 뒤에 붙는다 — 숨긴 마지막 한 장 대신 다른 세션이 오르지 않는다', () => {
    const iso = (msAgo: number): string => new Date(NOW - msAgo).toISOString();
    const D = 24 * 60 * 60 * 1000;
    const board = build([
      win('w', [
        sess('latest', { active: false, lastActiveAt: iso(2 * D), boardHiddenAt: iso(D) }),
        sess('older', { active: false, lastActiveAt: iso(3 * D) }),
      ]),
    ]);
    assert.deepEqual(board[0].cards.map((c) => [c.sessionId, c.hidden]), [['latest', true]]);
  });

  it('세션이 없는 창은 빠지고, 닫힌 세션만 있는 창은 남는다', () => {
    const board = build([win('empty', []), win('closedOnly', [sess('x', { active: false })]), win('full', [sess('y')])]);
    assert.deepEqual(board.map((d) => d.workspaceId), ['closedOnly', 'full']);
  });

  it('isThisWindow는 그 창의 pid 목록에 이 창 pid가 있을 때다', () => {
    const board = build(
      [win('mine', [sess('a')], { pids: [100, 7] }), win('other', [sess('b')], { pids: [8] })],
      { owner: () => 8 , thisPid: 100 },
    );
    // mine의 세션은 소유 pid 8이 mine의 표시 pid가 아니라 닫힌 카드다
    assert.deepEqual(board.map((d) => [d.workspaceId, d.isThisWindow]), [['mine', true], ['other', false]]);
    assert.equal(board[0].cards[0].closed, true);
    const board2 = build([win('mine', [sess('a')], { pids: [100, 7] })], { owner: () => 7 });
    assert.equal(board2[0].isThisWindow, true);
  });
});
