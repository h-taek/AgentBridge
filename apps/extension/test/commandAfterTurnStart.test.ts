// 첫 턴이 시작된 뒤 넣는 명령 — agy는 --remote-control을 켠 채 -i로 띄우면 첫 턴을 화면에
// 그리지 않는다. 그래서 원격 컨트롤을 기동 인자 대신 첫 턴 시작 뒤의 입력으로 켠다.
import { strict as assert } from 'assert';
import { promises as fs } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  resolveTurnStartFile,
  resolveTurnSignalFile,
  resolvePermissionWaitFile,
  sendAfterTurnStart,
} from '@agentbridge/core';

describe('sendAfterTurnStart — 첫 턴 시작 뒤 한 번 넣기', () => {
  const SID = 'sess-after-start-1';
  let ws: string;
  let ctrl: AbortController;

  beforeEach(async () => {
    ws = await fs.mkdtemp(join(tmpdir(), 'ab-after-start-'));
    await fs.mkdir(join(ws, 'sessions', SID), { recursive: true });
    ctrl = new AbortController();
  });

  afterEach(async () => {
    ctrl.abort();
    await fs.rm(ws, { recursive: true, force: true });
  });

  const start = (sent: string[]) =>
    sendAfterTurnStart({
      workspaceDir: ws,
      sessionId: SID,
      text: '/remote-control',
      send: (t) => {
        sent.push(t);
        return true;
      },
      signal: ctrl.signal,
      intervalMs: 20,
    });

  it('턴 시작 신호가 생기면 한 번만 넣는다', async () => {
    const sent: string[] = [];
    const done = start(sent);
    await new Promise((r) => setTimeout(r, 60));
    assert.deepEqual(sent, []);

    await fs.writeFile(resolveTurnStartFile(ws, SID), '{}');
    assert.equal(await done, true);
    await fs.writeFile(resolveTurnSignalFile(ws, SID), '{}');
    await new Promise((r) => setTimeout(r, 60));
    assert.deepEqual(sent, ['/remote-control']);
  });

  it('시작 신호 없이 종료 신호만 와도 넣는다', async () => {
    const sent: string[] = [];
    const done = start(sent);
    await fs.writeFile(resolveTurnSignalFile(ws, SID), '{}');
    assert.equal(await done, true);
    assert.deepEqual(sent, ['/remote-control']);
  });

  it('신호 전에 멈추면 넣지 않는다', async () => {
    const sent: string[] = [];
    const done = start(sent);
    ctrl.abort();
    assert.equal(await done, false);
    await fs.writeFile(resolveTurnStartFile(ws, SID), '{}');
    await new Promise((r) => setTimeout(r, 60));
    assert.deepEqual(sent, []);
  });
  it('넣기가 거절되면(false) 끝내지 않고 다음 확인에서 다시 넣는다', async () => {
    const tries: string[] = [];
    let accept = false;
    const done = sendAfterTurnStart({
      workspaceDir: ws,
      sessionId: SID,
      text: '/remote-control',
      send: async (t) => {
        tries.push(t);
        return accept;
      },
      signal: ctrl.signal,
      intervalMs: 20,
    });
    await fs.writeFile(resolveTurnStartFile(ws, SID), '{}');
    await new Promise((r) => setTimeout(r, 80));
    assert.ok(tries.length >= 1, '거절된 시도가 있어야 한다');
    const before = tries.length;
    accept = true;
    assert.equal(await done, true);
    assert.ok(tries.length > before);
    const after = tries.length;
    await new Promise((r) => setTimeout(r, 80));
    assert.equal(tries.length, after, '넣은 뒤에는 다시 넣지 않는다');
  });

  it('넣기가 던지면 멈추고 false로 끝난다', async () => {
    let calls = 0;
    const done = sendAfterTurnStart({
      workspaceDir: ws,
      sessionId: SID,
      text: '/remote-control',
      send: () => {
        calls += 1;
        throw new Error('죽었다');
      },
      signal: ctrl.signal,
      intervalMs: 20,
    });
    await fs.writeFile(resolveTurnStartFile(ws, SID), '{}');
    assert.equal(await done, false);
    await new Promise((r) => setTimeout(r, 80));
    assert.equal(calls, 1);
  });

  describe('승인 대기 중에는 넣지 않는다 — Enter가 도구 실행을 승인해 버린다', () => {
    const turnStart = (at: number) => JSON.stringify({ agent: 'agy', event: 'UserPromptSubmit', at });
    const permissionWait = (at: number) => JSON.stringify({ agent: 'agy', event: 'PermissionRequest', at });

    it('승인 대기가 풀릴 때까지 미뤘다가 넣는다', async () => {
      const sent: string[] = [];
      const t = Date.now();
      await fs.writeFile(resolveTurnStartFile(ws, SID), turnStart(t));
      await fs.writeFile(resolvePermissionWaitFile(join(ws, 'sessions', SID)), permissionWait(t + 1));
      const done = start(sent);
      await new Promise((r) => setTimeout(r, 150));
      assert.deepEqual(sent, []);

      await fs.unlink(resolvePermissionWaitFile(join(ws, 'sessions', SID)));
      assert.equal(await done, true);
      assert.deepEqual(sent, ['/remote-control']);
    });

    it('승인 대기가 아니면(지난 턴의 잔여 대기 파일) 전처럼 바로 넣는다', async () => {
      const sent: string[] = [];
      const t = Date.now();
      await fs.writeFile(resolvePermissionWaitFile(join(ws, 'sessions', SID)), permissionWait(t - 1000));
      await fs.writeFile(resolveTurnStartFile(ws, SID), turnStart(t));
      assert.equal(await start(sent), true);
      assert.deepEqual(sent, ['/remote-control']);
    });

    it('기다리는 중에 멈추면 넣지 않는다', async () => {
      const sent: string[] = [];
      const t = Date.now();
      await fs.writeFile(resolveTurnStartFile(ws, SID), turnStart(t));
      await fs.writeFile(resolvePermissionWaitFile(join(ws, 'sessions', SID)), permissionWait(t + 1));
      const done = start(sent);
      await new Promise((r) => setTimeout(r, 80));
      ctrl.abort();
      assert.equal(await done, false);
      await fs.unlink(resolvePermissionWaitFile(join(ws, 'sessions', SID)));
      await new Promise((r) => setTimeout(r, 80));
      assert.deepEqual(sent, []);
    });
  });
});
