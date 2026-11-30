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

  async function seed(wid: string, title: string, sids: string[], marker: boolean, ownerPid: number): Promise<void> {
    const wsDir = join(root, 'workspaces', wid);
    const now = new Date().toISOString();
    const sessions = sids.map((sid) => ({
      sessionId: sid, model: 'claude', kind: 'cli', title: `t-${sid.slice(0, 4)}`,
      createdAt: now, closedAt: null, modelSessionId: null,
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
        app: 'extension', pid: ownerPid, acquiredAt: Date.now() - 5000, cols: 80, rows: 24,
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
});
