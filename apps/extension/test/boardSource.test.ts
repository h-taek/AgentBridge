import { strict as assert } from 'assert';
import { promises as fs } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { randomUUID } from 'crypto';
import { windowMarkerPath } from '@agentbridge/core';
import { initCoreForTest } from './helpers';
import { readBoard } from '../src/views/boardSource';

describe('boardSource', () => {
  let root: string;

  beforeEach(async () => {
    root = await fs.mkdtemp(join(tmpdir(), 'agentbridge-board-'));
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
    opts: { acquiredAt?: number | null; extra?: Record<string, object>; folderPath?: string } = {},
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
      await fs.writeFile(
        windowMarkerPath(wsDir, ownerPid),
        JSON.stringify({
          pid: ownerPid,
          openedAt: Date.now(),
          ...(opts.folderPath ? { folderPath: opts.folderPath } : {}),
        }),
      );
    }
  }

  it('창이 있는 워크스페이스는 창 순서로, 창이 없는 워크스페이스는 그 뒤에 닫힌 카드로 놓는다', async () => {
    const w1 = randomUUID(), w2 = randomUUID(), w3 = randomUUID();
    const s1 = randomUUID(), s2 = randomUUID(), s3 = randomUUID();
    await seed(w1, 'here', [s1], true, process.pid);
    await seed(w2, 'there', [s2], true, process.ppid);
    await seed(w3, 'nowindow', [s3], false, process.pid); // 창 없음 — 탭이 열려 있던 세션도 닫힌 카드다

    const board = await readBoard({ thisPid: process.pid });
    assert.equal(board.length, 3);
    assert.equal(board[2].workspaceId, w3);
    assert.equal(board[2].isThisWindow, false);
    assert.equal(board[2].folderPath, '/p/nowindow');
    assert.deepEqual(board[2].cards.map((c) => [c.sessionId, c.closed]), [[s3, true]]);
    const here = board.find((d) => d.workspaceId === w1)!;
    assert.equal(here.isThisWindow, true);
    assert.equal(here.cards[0].sessionId, s1);
    assert.equal(here.cards[0].sessionDir, join(root, 'workspaces', w1, 'sessions', s1));
    assert.equal(board.find((d) => d.workspaceId === w2)!.isThisWindow, false);
  });

  it('창이 없는 워크스페이스는 workspace.json이 2주 넘게 그대로면 읽지 않는다', async () => {
    const w = randomUUID();
    await seed(w, 'stale', [randomUUID()], false, process.pid);
    const old = new Date(Date.now() - 15 * 24 * 60 * 60 * 1000);
    await fs.utimes(join(root, 'workspaces', w, 'workspace.json'), old, old);
    assert.deepEqual(await readBoard({ thisPid: process.pid }), []);
  });

  it('숨긴 세션은 카드에 숨김으로 싣고, 기간이 지나 보드에서 빠진 세션의 숨김은 푼다', async () => {
    const w = randomUUID();
    const shown = randomUUID(), gone = randomUUID();
    const hiddenAt = new Date().toISOString();
    const old = new Date(Date.now() - 3 * 24 * 60 * 60 * 1000).toISOString();
    // 창 없음: shown은 방금 대화한 숨긴 세션, gone은 사흘 전 대화한 숨긴 세션(24시간 밖, 마지막 한 장도 아니다).
    await seed(w, 'hide', [shown, gone], false, process.pid, {
      extra: {
        [shown]: { boardHiddenAt: hiddenAt, lastChattedAt: new Date().toISOString() },
        [gone]: { boardHiddenAt: hiddenAt, lastChattedAt: old },
      },
    });
    const board = await readBoard({ thisPid: process.pid });
    assert.deepEqual(board[0].cards.map((c) => [c.sessionId, c.hidden]), [[shown, true]]);
    const meta = JSON.parse(await fs.readFile(join(root, 'workspaces', w, 'workspace.json'), 'utf8')) as {
      sessions: Array<{ sessionId: string; boardHiddenAt?: string }>;
    };
    const at = (sid: string): string | undefined => meta.sessions.find((s) => s.sessionId === sid)?.boardHiddenAt;
    assert.equal(at(shown), hiddenAt);
    assert.equal(at(gone), undefined);
  });

  it('창 표시의 폴더 경로를 창 보기에 싣고, 표시에 없으면 workspacePath를 쓴다', async () => {
    const w1 = randomUUID(), w2 = randomUUID();
    await seed(w1, 'withpath', [randomUUID()], true, process.pid, { folderPath: '/opened/withpath' });
    await seed(w2, 'nopath', [randomUUID()], true, process.ppid);
    const board = await readBoard({ thisPid: process.pid });
    assert.equal(board.find((d) => d.workspaceId === w1)!.folderPath, '/opened/withpath');
    assert.equal(board.find((d) => d.workspaceId === w2)!.folderPath, '/p/nopath');
  });

  describe('카드 활동 — 원래 상태값을 그대로 넘긴다', () => {
    // 세션 폴더에 턴 시작·끝·승인 대기 신호를 심는다.
    async function signals(
      wid: string,
      sid: string,
      sig: { start?: number; end?: number; wait?: number },
    ): Promise<void> {
      const dir = join(root, 'workspaces', wid, 'sessions', sid);
      const ev = (event: string, at: number) => JSON.stringify({ agent: 'claude', event, sessionId: sid, at });
      if (sig.start !== undefined) await fs.writeFile(join(dir, 'turn-start.json'), ev('UserPromptSubmit', sig.start));
      if (sig.end !== undefined) await fs.writeFile(join(dir, 'turn-signal.json'), ev('Stop', sig.end));
      if (sig.wait !== undefined) await fs.writeFile(join(dir, 'permission-wait.json'), ev('PermissionRequest', sig.wait));
    }

    it('waiting은 바뀌지 않고 그대로 간다 — 열어 본 시각이 뒤여도', async () => {
      const w = randomUUID(), s = randomUUID();
      const t = Date.now() - 5_000;
      await seed(w, 'wait', [s], true, process.pid, {
        extra: { [s]: { lastOpenedAt: new Date().toISOString() } },
      });
      await signals(w, s, { start: t, wait: t + 1_000 });
      const board = await readBoard({ thisPid: process.pid });
      assert.equal(board[0].cards[0].activity, 'waiting');
    });

    it('턴이 끝난 뒤 열어 보지 않았으면 done이다', async () => {
      const w = randomUUID(), s = randomUUID();
      const t = Date.now() - 10_000;
      await seed(w, 'done', [s], true, process.pid, {
        extra: { [s]: { lastOpenedAt: new Date(t - 1_000).toISOString() } },
      });
      await signals(w, s, { start: t, end: t + 1_000 });
      const board = await readBoard({ thisPid: process.pid });
      assert.equal(board[0].cards[0].activity, 'done');
    });

    it('턴이 끝난 뒤 열어 봤으면(lastOpenedAt이 끝보다 뒤) done이 꺼져 idle이다', async () => {
      const w = randomUUID(), s = randomUUID();
      const t = Date.now() - 10_000;
      await seed(w, 'seen', [s], true, process.pid, {
        extra: { [s]: { lastOpenedAt: new Date(t + 2_000).toISOString() } },
      });
      await signals(w, s, { start: t, end: t + 1_000 });
      const board = await readBoard({ thisPid: process.pid });
      assert.equal(board[0].cards[0].activity, 'idle');
    });
  });

  it('워크스페이스 폴더가 없으면 빈 판이다', async () => {
    assert.deepEqual(await readBoard(), []);
  });

  it('소유 기록이 그 창 프로세스가 뜨기 전에 잡힌 것이면(같은 pid의 앞선 프로세스) 닫힌 카드다', async () => {
    const w = randomUUID(), s = randomUUID();
    await seed(w, 'stale-owner', [s], true, process.pid, { acquiredAt: 1_000 });
    const board = await readBoard({ thisPid: process.pid });
    assert.equal(board[0]?.cards[0]?.sessionId, s);
    assert.equal(board[0]?.cards[0]?.closed, true);
  });

  it('acquiredAt이 프로세스 시작 직전(여유 2초 안쪽)이면 카드가 된다', async () => {
    const w = randomUUID(), s = randomUUID();
    const startedAt = Date.now() - Math.floor(process.uptime() * 1000);
    await seed(w, 'edge', [s], true, process.pid, { acquiredAt: startedAt - 1_000 });
    const board = await readBoard({ thisPid: process.pid });
    assert.equal(board[0]?.cards[0]?.sessionId, s);
    assert.equal(board[0]?.cards[0]?.closed, false);
  });

  it('acquiredAt이 없는 구 스키마 소유는 pid만 본다', async () => {
    const w = randomUUID(), s = randomUUID();
    await seed(w, 'legacy', [s], true, process.pid, { acquiredAt: null });
    const board = await readBoard({ thisPid: process.pid });
    assert.equal(board[0]?.cards[0]?.sessionId, s);
    assert.equal(board[0]?.cards[0]?.closed, false);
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
    const board = await readBoard({ thisPid: process.pid });
    assert.deepEqual(board[0].cards.map((card) => card.sessionId), [b, a]);
  });
});
