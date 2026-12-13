import { strict as assert } from 'assert';
import type { SessionMeta, SessionUpdatePatch } from '@agentbridge/core';
import {
  initSessionNaming,
  renameSession,
  flushPendingTitle,
  syncTitleFromHarness,
} from '../src/core/sessionNaming';

// 이름 흐름 (0.11.0 spec/03 §2·§3). 하니스는 가짜다 — 하니스 세션 id가 있어야 넣을 곳이 있다.
describe('세션 이름 흐름', () => {
  let session: SessionMeta;
  let harnessName: string | null;
  let failWrite: boolean;
  let writes: string[];
  let warnings: string[];

  beforeEach(() => {
    session = {
      sessionId: 's1',
      model: 'codex',
      modelSessionId: null,
      createdAt: '2026-12-13T00:00:00.000Z',
      closedAt: null,
    };
    harnessName = null;
    failWrite = false;
    writes = [];
    warnings = [];
    initSessionNaming({
      store: {
        loadSession: async () => ({ ...session }),
        updateSessionMeta: async (_w: string, _s: string, patch: SessionUpdatePatch) => {
          session = { ...session, ...patch } as SessionMeta;
        },
      },
      ops: {
        read: async () => harnessName,
        write: async (s, _live, name) => {
          if (!s.modelSessionId) return 'no-target';
          if (failWrite) throw new Error('하니스 거절');
          writes.push(name);
          harnessName = name;
          return 'done';
        },
      },
      liveProcess: () => undefined,
      onTitleChanged: () => {},
      warn: (m) => warnings.push(m),
    });
  });

  it('첫 턴 전에 바꾼 이름은 하니스 자동 이름에 덮이지 않고, 하니스 세션이 생기면 들어간다', async () => {
    await renameSession('w', 's1', '01 작업');
    assert.equal(session.title, '01 작업');
    assert.equal(session.pendingHarnessTitle, '01 작업');
    assert.deepEqual(writes, []);

    // 하니스 세션은 아직 우리에게 안 잡혔는데 하니스가 자동 이름을 지었다.
    harnessName = '자동 이름';
    await syncTitleFromHarness('w', 's1');
    assert.equal(session.title, '01 작업');

    session = { ...session, modelSessionId: 'thread-1' };
    await flushPendingTitle('w', 's1');
    assert.deepEqual(writes, ['01 작업']);
    assert.equal(session.pendingHarnessTitle, undefined);
    assert.equal(session.title, '01 작업');
  });

  it('하니스에 넣지 못하면 알리고 하니스 이름으로 되돌린다', async () => {
    session = { ...session, modelSessionId: 'thread-1', title: '하니스 이름' };
    harnessName = '하니스 이름';
    failWrite = true;

    await renameSession('w', 's1', '새 이름');

    assert.equal(session.title, '하니스 이름');
    assert.equal(session.pendingHarnessTitle, undefined);
    assert.equal(warnings.length, 1);
  });
});
