import { strict as assert } from 'assert';
import type { SessionActivity } from '@agentbridge/core';
import type { SessionMeta } from '../src/core/sessionRegistry';
import { buildDeck, type DeckWindowInput } from '../src/views/deckModel';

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

function win(id: string, sessions: SessionMeta[], over: Partial<DeckWindowInput> = {}): DeckWindowInput {
  return { workspaceId: id, title: id, workspacePath: `/p/${id}`, pids: [100], openedAt: 1, sessions, ...over };
}

function build(
  windows: DeckWindowInput[],
  opts: { owner?: (w: string, s: string) => number | undefined; act?: Record<string, SessionActivity>; thisPid?: number } = {},
) {
  return buildDeck({
    windows,
    ownerPidOf: opts.owner ?? (() => 100),
    activityOf: (_w, s) => opts.act?.[s] ?? 'idle',
    sessionDirOf: (w, s) => `/store/${w}/${s}`,
    thisPid: opts.thisPid ?? 100,
    now: NOW,
  });
}

describe('deckModel', () => {
  it('창 보기는 창 표시의 폴더 경로를 싣고, 없으면(구버전 표시) workspacePath를 쓴다', () => {
    const deck = build([
      win('with', [sess('a')], { folderPath: '/opened/with' }),
      win('without', [sess('b')]),
    ]);
    assert.equal(deck.find((w) => w.workspaceId === 'with')!.folderPath, '/opened/with');
    assert.equal(deck.find((w) => w.workspaceId === 'without')!.folderPath, '/p/without');
  });

  it('창은 openedAt 순이다', () => {
    const deck = build([
      win('late', [sess('a')], { openedAt: 30 }),
      win('early', [sess('b')], { openedAt: 10 }),
      win('mid', [sess('c')], { openedAt: 20 }),
    ]);
    assert.deepEqual(deck.map((d) => d.workspaceId), ['early', 'mid', 'late']);
  });

  it('열린 세션이면서 소유 pid가 그 워크스페이스의 살아 있는 표시 pid일 때만 카드가 된다', () => {
    const deck = build(
      [
        win('w1', [sess('open'), sess('closed', { active: false }), sess('foreign'), sess('noowner')], {
          pids: [100, 101],
        }),
      ],
      { owner: (_w, s) => ({ open: 101, closed: 100, foreign: 999, noowner: undefined } as Record<string, number | undefined>)[s] },
    );
    assert.deepEqual(deck[0].cards.map((c) => c.sessionId), ['open']);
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
    const deck = build([win('w', sessions)]);
    assert.deepEqual(deck[0].cards.map((c) => c.sessionId), ['p1', 'c1', 'p2', 'c2', 'c3']);
  });

  it('부모 카드는 자기 상태만 띠고 값은 원래 그대로다', () => {
    const sessions = [sess('p'), sess('c', { parentSessionId: 'p' })];
    const deck = build([win('w', sessions)], { act: { p: 'idle', c: 'running' } });
    assert.equal(deck[0].cards[0].activity, 'idle');
    assert.equal(deck[0].cards[1].activity, 'running');
  });

  it('카드 필드: 이름·모델·세션 폴더·경과 시간', () => {
    const deck = build([win('w', [sess('a', { name: '작업', model: 'codex' })])]);
    assert.deepEqual(deck[0].cards[0], {
      sessionId: 'a',
      sessionDir: '/store/w/a',
      name: '작업',
      model: 'codex',
      activity: 'idle',
      timeAgo: '5m ago',
    });
  });

  it('카드가 없는 창은 빠진다', () => {
    const deck = build([win('empty', [sess('x', { active: false })]), win('full', [sess('y')])]);
    assert.deepEqual(deck.map((d) => d.workspaceId), ['full']);
  });

  it('isThisWindow는 그 창의 pid 목록에 이 창 pid가 있을 때다', () => {
    const deck = build(
      [win('mine', [sess('a')], { pids: [100, 7] }), win('other', [sess('b')], { pids: [8] })],
      { owner: () => 8 , thisPid: 100 },
    );
    // mine의 세션은 소유 pid 8이 mine의 표시 pid가 아니라 카드가 아니다 → 빠진다
    assert.deepEqual(deck.map((d) => [d.workspaceId, d.isThisWindow]), [['other', false]]);
    const deck2 = build([win('mine', [sess('a')], { pids: [100, 7] })], { owner: () => 7 });
    assert.equal(deck2[0].isThisWindow, true);
  });
});
