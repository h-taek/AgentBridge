import { strict as assert } from 'assert';
import { promises as fs } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { randomUUID } from 'crypto';
import { windowMarkerPath } from '@agentbridge/core';
import { initCoreForTest } from './helpers';
import { readDeck } from '../src/views/deckSource';

describe('deckSource', () => {
  let root: string;

  beforeEach(async () => {
    root = await fs.mkdtemp(join(tmpdir(), 'agentbridge-deck-'));
    initCoreForTest(root);
  });
  afterEach(async () => {
    await fs.rm(root, { recursive: true, force: true });
  });

  // acquiredAt: 생략하면 지금(프로세스가 뜬 뒤), null이면 기록에서 뺀다(구 스키마).
  async function seed(
    wid: string,
    title: string,
    sids: string[],
    marker: boolean,
    ownerPid: number,
    opts: { acquiredAt?: number | null; extra?: Record<string, object> } = {},
  ): Promise<void> {
    const wsDir = join(root, 'workspaces', wid);
    const now = new Date().toISOString();
    const sessions = sids.map((sid) => ({
      sessionId: sid, model: 'claude', kind: 'cli', title: `t-${sid.slice(0, 4)}`,
      createdAt: now, closedAt: null, modelSessionId: null, ...(opts.extra?.[sid] ?? {}),
    }));
    await fs.mkdir(wsDir, { recursive: true });
    await fs.writeFile(join(wsDir, 'workspace.json'), JSON.stringify({
      workspaceId: wid, title, createdAt: now, updatedAt: now, workspacePath: `/p/${title}`,
      sessions, primarySessionId: sids[0] ?? null, compactionInProgress: null,
    }));
    for (const sid of sids) {
      const sdir = join(wsDir, 'sessions', sid);
      await fs.mkdir(sdir, { recursive: true });
      await fs.writeFile(join(sdir, 'owner.json'), JSON.stringify({
        app: 'extension', pid: ownerPid, cols: 80, rows: 24,
        ...(opts.acquiredAt === null ? {} : { acquiredAt: opts.acquiredAt ?? Date.now() }),
      }));
    }
    if (marker) {
      await fs.mkdir(join(wsDir, 'windows'), { recursive: true });
      await fs.writeFile(windowMarkerPath(wsDir, ownerPid), JSON.stringify({ pid: ownerPid, openedAt: Date.now() }));
    }
  }

  it('살아 있는 창 표시가 있는 워크스페이스만 읽어 한 판을 만든다', async () => {
    const w1 = randomUUID(), w2 = randomUUID(), w3 = randomUUID();
    const s1 = randomUUID(), s2 = randomUUID(), s3 = randomUUID();
    await seed(w1, 'here', [s1], true, process.pid);
    await seed(w2, 'there', [s2], true, process.ppid);
    await seed(w3, 'nowindow', [s3], false, process.pid); // 표시 없음 — 읽지 않는다

    const deck = await readDeck({ thisPid: process.pid });
    assert.deepEqual(deck.map((d) => d.workspaceId).sort(), [w1, w2].sort());
    const here = deck.find((d) => d.workspaceId === w1)!;
    assert.equal(here.isThisWindow, true);
    assert.equal(here.cards[0].sessionId, s1);
    assert.equal(here.cards[0].sessionDir, join(root, 'workspaces', w1, 'sessions', s1));
    assert.equal(deck.find((d) => d.workspaceId === w2)!.isThisWindow, false);
  });

  it('워크스페이스 폴더가 없으면 빈 판이다', async () => {
    assert.deepEqual(await readDeck(), []);
  });

  it('소유 기록이 그 창 프로세스가 뜨기 전에 잡힌 것이면(같은 pid의 앞선 프로세스) 카드가 아니다', async () => {
    const w = randomUUID(), s = randomUUID();
    await seed(w, 'stale-owner', [s], true, process.pid, { acquiredAt: 1_000 });
    assert.deepEqual(await readDeck({ thisPid: process.pid }), []);
  });

  it('acquiredAt이 프로세스 시작 직전(여유 2초 안쪽)이면 카드가 된다', async () => {
    const w = randomUUID(), s = randomUUID();
    const startedAt = Date.now() - Math.floor(process.uptime() * 1000);
    await seed(w, 'edge', [s], true, process.pid, { acquiredAt: startedAt - 1_000 });
    const deck = await readDeck({ thisPid: process.pid });
    assert.equal(deck[0]?.cards[0]?.sessionId, s);
  });

  it('acquiredAt이 없는 구 스키마 소유는 pid만 본다', async () => {
    const w = randomUUID(), s = randomUUID();
    await seed(w, 'legacy', [s], true, process.pid, { acquiredAt: null });
    const deck = await readDeck({ thisPid: process.pid });
    assert.equal(deck[0]?.cards[0]?.sessionId, s);
  });

  it('왼쪽 목록과 같은 거름·정렬: 정리된 서브는 빠지고 최근 대화 순이다', async () => {
    const w = randomUUID();
    const [a, b, c] = [randomUUID(), randomUUID(), randomUUID()];
    await seed(w, 'order', [a, b, c], true, process.pid, {
      extra: {
        [a]: { lastChattedAt: '2026-01-01T00:00:00.000Z' },
        [b]: { lastChattedAt: '2026-03-01T00:00:00.000Z' },
        [c]: { cleanedAt: '2026-04-01T00:00:00.000Z', lastChattedAt: '2026-04-01T00:00:00.000Z' },
      },
    });
    const deck = await readDeck({ thisPid: process.pid });
    assert.deepEqual(deck[0].cards.map((card) => card.sessionId), [b, a]);
  });
});
