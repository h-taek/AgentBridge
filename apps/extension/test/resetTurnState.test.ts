// 새 PTY를 띄우기 직전 턴 상태를 기본값으로 되돌린다 — 종료 신호 없이 닫힌 세션의 잔여 시작 파일 제거.
import { strict as assert } from 'assert';
import { promises as fs } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  resetTurnState,
  computeSessionActivity,
  readSessionActivityInputs,
  resolveTurnStartFile,
  resolveTurnSignalFile,
  resolvePermissionWaitFile,
} from '@agentbridge/core';

async function exists(p: string): Promise<boolean> {
  return fs.access(p).then(() => true, () => false);
}

describe('resetTurnState — 새 PTY의 기본 상태', () => {
  const SID = 'sess-reset-1';
  let ws: string;
  let dir: string;

  beforeEach(async () => {
    ws = await fs.mkdtemp(join(tmpdir(), 'ab-reset-'));
    dir = join(ws, 'sessions', SID);
    await fs.mkdir(dir, { recursive: true });
  });
  afterEach(async () => {
    await fs.rm(ws, { recursive: true, force: true });
  });

  it('turn-start.json과 permission-wait.json을 지우고 turn-signal.json은 둔다', async () => {
    const start = resolveTurnStartFile(ws, SID);
    const signal = resolveTurnSignalFile(ws, SID);
    const wait = resolvePermissionWaitFile(dir);
    await fs.writeFile(start, JSON.stringify({ agent: 'codex', event: 'UserPromptSubmit', sessionId: SID, at: 100 }));
    await fs.writeFile(signal, JSON.stringify({ agent: 'codex', event: 'Stop', sessionId: SID, transcriptPath: '/t', complete: true, at: 50 }));
    await fs.writeFile(wait, JSON.stringify({ agent: 'codex', event: 'PermissionRequest', at: 110 }));

    await resetTurnState(dir);

    assert.equal(await exists(start), false);
    assert.equal(await exists(wait), false);
    assert.equal(await exists(signal), true);
  });

  it('파일이 없어도 던지지 않는다', async () => {
    await resetTurnState(dir);
    await resetTurnState(dir);
  });

  it('하나만 있어도 된다', async () => {
    const wait = resolvePermissionWaitFile(dir);
    await fs.writeFile(wait, JSON.stringify({ agent: 'claude', event: 'PermissionRequest', at: 1 }));
    await resetTurnState(dir);
    assert.equal(await exists(wait), false);
  });

  it('없는 폴더여도 던지지 않는다', async () => {
    await resetTurnState(join(ws, 'sessions', 'no-such-session'));
  });

  it('종료 신호 없이 남은 옛 시작 파일 — 리셋 전에는 진행 중, 뒤에는 idle(열람 후)·done(미열람)', async () => {
    const DAY = 86_400_000;
    const now = Date.now();
    await fs.writeFile(
      resolveTurnStartFile(ws, SID),
      JSON.stringify({ agent: 'codex', event: 'UserPromptSubmit', sessionId: SID, at: now - 9 * DAY }),
    );
    await fs.writeFile(
      resolveTurnSignalFile(ws, SID),
      JSON.stringify({ agent: 'codex', event: 'Stop', sessionId: SID, transcriptPath: '/t', complete: true, at: now - 12 * DAY }),
    );

    const before = await readSessionActivityInputs(ws, SID);
    assert.notEqual(computeSessionActivity(before, now), 'idle');
    assert.ok(['running', 'unknown'].includes(computeSessionActivity(before, now)), '리셋 전에는 도는 턴으로 읽힌다');

    await resetTurnState(dir);

    const after = await readSessionActivityInputs(ws, SID);
    assert.equal(after.startAt, undefined);
    assert.equal(after.endAt, now - 12 * DAY);
    // 마지막 열람이 종료보다 뒤면 idle.
    assert.equal(computeSessionActivity({ ...after, viewedAt: now - 1 * DAY }, now), 'idle');
    // 열람 기록이 없으면 기존 규칙대로 done.
    assert.equal(computeSessionActivity(after, now), 'done');
  });
});
