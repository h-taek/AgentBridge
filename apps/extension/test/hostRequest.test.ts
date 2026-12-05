import { strict as assert } from 'assert';
import { execFile } from 'child_process';
import { promisify } from 'util';
import { promises as fsp } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  sendHostRequest,
  claimHostRequest,
  completeHostRequest,
  hostRequestPath,
  hostResultPath,
  hostClaimedPath,
  hostRequestsDir,
  isSafeHostRequestId,
  sweepHostRequestFiles,
  HOST_REQUEST_SWEEP_AGE_MS,
  startHostRequestHandler,
  timeoutForKind,
  HOST_AGENT_MODELS,
  HOST_SESSION_REVEAL,
} from '@agentbridge/core';

// 호스트 핸드셰이크 통로 (0.5.0 3단계 W6, B-5).
// 요청은 세션 폴더에 놓이고 그 세션을 소유한 호스트만 집는다. 기다림에는 시한이 있다.
describe('hostRequest — 왕복·시한·경합 (0.5.0 W6)', () => {
  let tmp: string;
  let storageRoot: string;
  let sessionDir: string;

  beforeEach(async () => {
    tmp = await fsp.mkdtemp(join(tmpdir(), 'ab-hostreq-'));
    storageRoot = join(tmp, 'storage');
    sessionDir = join(storageRoot, 'workspaces', 'ws-1', 'sessions', 'sid-1');
    await fsp.mkdir(sessionDir, { recursive: true });
  });

  afterEach(async () => {
    if (tmp) await fsp.rm(tmp, { recursive: true, force: true });
  });

  it('왕복 — 자식 프로세스가 요청하고 호스트가 답한다', async () => {
    // CLI는 별도 프로세스라 같은 메모리를 공유하지 않는다. 자식으로 띄워 파일만으로 오가는지 본다.
    const script = `
      const { sendHostRequest } = require(${JSON.stringify(require.resolve('@agentbridge/core'))});
      sendHostRequest(${JSON.stringify(sessionDir)}, { id: 'r1', kind: 'ping', at: Date.now() }, { timeoutMs: 8000 })
        .then((r) => { process.stdout.write(JSON.stringify(r)); });
    `;
    const watcher = startHostRequestHandler({
      storageRoot,
      handlers: { ping: (req) => `pong:${req.id}` },
      ownsSession: async () => true,
    });
    try {
      const { stdout } = await promisify(execFile)('node', ['-e', script], { timeout: 15000 });
      const res = JSON.parse(stdout);
      assert.equal(res.ok, true, `왕복 실패: ${stdout}`);
      assert.equal(res.output, 'pong:r1');
    } finally {
      watcher.stop();
    }
  }).timeout(20000);

  it('시한을 넘기면 실패로 끝내고 무엇을 시켰는지 남긴다', async () => {
    const res = await sendHostRequest(
      sessionDir,
      { id: 'r-timeout', kind: 'ping', at: 0 },
      { timeoutMs: 120 },
    );
    assert.equal(res.ok, false);
    assert.match(res.output, /ping/);
    assert.match(res.output, /어느 창도 요청을 집지 않아 실행되지 않았다/);
    assert.match(res.output, /다시 시도해도 된다/);
    assert.match(res.output, /다시 불러온다/);
    // 안 집힌 요청은 보낸 쪽이 치운다.
    await assert.rejects(fsp.access(hostRequestPath(sessionDir, 'r-timeout')));
  });

  it('호스트가 집었지만 답하지 않고 시한이 지나면 실행됐을 수 있다고 알린다', async () => {
    let t = 0;
    const sleep = async (): Promise<void> => {
      // 첫 폴링 뒤에 가짜 호스트가 집는다. 결과는 끝내 쓰지 않는다.
      if (t === 0) await claimHostRequest(sessionDir, 'r-claimed');
      t += 100;
    };
    const res = await sendHostRequest(
      sessionDir,
      { id: 'r-claimed', kind: 'ping', at: 0 },
      { timeoutMs: 300, now: () => t, sleep },
    );
    assert.equal(res.ok, false);
    assert.match(res.output, /호스트가 요청을 받았지만 300ms 안에 답하지 않았다 \(ping\)/);
    assert.match(res.output, /실행됐을 수 있으니/);
    assert.doesNotMatch(res.output, /어느 창도/);
  });

  it('시한이 지나면 자기 안 집힌 요청만 치우고 남의 파일은 그대로 둔다', async () => {
    await fsp.mkdir(hostRequestsDir(sessionDir), { recursive: true });
    const other = { id: 'other', kind: 'ping', at: 0 };
    await fsp.writeFile(hostRequestPath(sessionDir, 'other'), JSON.stringify(other));
    await fsp.writeFile(hostResultPath(sessionDir, 'other-res'), '{}');
    await fsp.writeFile(hostClaimedPath(sessionDir, 'other-claimed'), '{}');
    const res = await sendHostRequest(sessionDir, { id: 'mine', kind: 'ping', at: 0 }, { timeoutMs: 100 });
    assert.equal(res.ok, false);
    await assert.rejects(fsp.access(hostRequestPath(sessionDir, 'mine')));
    await fsp.access(hostRequestPath(sessionDir, 'other'));
    await fsp.access(hostResultPath(sessionDir, 'other-res'));
    await fsp.access(hostClaimedPath(sessionDir, 'other-claimed'));
  });

  it('요청이 이미 쌓여 있어도 두 번째 요청이 거절되지 않고 큐에 선다', async () => {
    await fsp.mkdir(hostRequestsDir(sessionDir), { recursive: true });
    await fsp.writeFile(hostRequestPath(sessionDir, 'first'), JSON.stringify({ id: 'first', kind: 'ping', at: 0 }));
    const res = await sendHostRequest(sessionDir, { id: 'second', kind: 'ping', at: 0 }, { timeoutMs: 80 });
    assert.doesNotMatch(res.output, /처리 중/);
    assert.match(res.output, /어느 창도 요청을 집지 않아 실행되지 않았다/);
  });

  it('창이 둘이면 먼저 집는 쪽만 이긴다', async () => {
    await fsp.mkdir(hostRequestsDir(sessionDir), { recursive: true });
    await fsp.writeFile(hostRequestPath(sessionDir, 'r2'), JSON.stringify({ id: 'r2', kind: 'ping', at: 0 }));
    const [a, b] = await Promise.all([claimHostRequest(sessionDir, 'r2'), claimHostRequest(sessionDir, 'r2')]);
    const won = [a, b].filter(Boolean);
    assert.equal(won.length, 1, '하나만 집어야 한다');
    assert.equal(won[0]!.id, 'r2');
  });

  it('결과를 쓰면 집은 파일이 사라지고 결과가 남는다', async () => {
    await fsp.mkdir(hostRequestsDir(sessionDir), { recursive: true });
    await fsp.writeFile(hostRequestPath(sessionDir, 'r3'), JSON.stringify({ id: 'r3', kind: 'ping', at: 0 }));
    const req = (await claimHostRequest(sessionDir, 'r3'))!;
    await completeHostRequest(sessionDir, { id: req.id, ok: true, output: 'pong', at: 0 });
    const raw = JSON.parse(await fsp.readFile(hostResultPath(sessionDir, 'r3'), 'utf8'));
    assert.equal(raw.output, 'pong');
    await assert.rejects(fsp.access(hostRequestPath(sessionDir, 'r3')));
    await assert.rejects(fsp.access(hostClaimedPath(sessionDir, 'r3')));
  });

  it('같은 세션의 두 보내는 쪽이 동시에 보내면 각자 자기 답장을 받는다', async () => {
    const watcher = startHostRequestHandler({
      storageRoot,
      handlers: { ping: async (req) => { await new Promise((r) => setTimeout(r, 30)); return `pong:${req.id}`; } },
      ownsSession: async () => true,
    });
    try {
      const [a, b] = await Promise.all([
        sendHostRequest(sessionDir, { id: 'cli-1', kind: 'ping', at: Date.now() }, { timeoutMs: 5000 }),
        sendHostRequest(sessionDir, { id: 'board-1', kind: 'ping', at: Date.now() }, { timeoutMs: 5000 }),
      ]);
      assert.equal(a.ok, true);
      assert.equal(a.output, 'pong:cli-1');
      assert.equal(b.ok, true);
      assert.equal(b.output, 'pong:board-1');
    } finally {
      watcher.stop();
    }
  }).timeout(10000);

  it('보내는 쪽은 남의 id의 답장을 지우지 않는다 — 느린 보내는 쪽의 답장이 기다리는 중에 둘째가 시작해도 남는다', async () => {
    await fsp.mkdir(hostRequestsDir(sessionDir), { recursive: true });
    // 느린 보내는 쪽(slow)의 답장이 이미 와 있지만 아직 안 읽혔다.
    await fsp.writeFile(
      hostResultPath(sessionDir, 'slow'),
      JSON.stringify({ id: 'slow', ok: true, output: 'for-slow', at: 0 }),
    );
    // 둘째가 시작해서 시한까지 간다.
    const second = await sendHostRequest(sessionDir, { id: 'fast', kind: 'ping', at: 0 }, { timeoutMs: 100 });
    assert.equal(second.ok, false);
    // 이제 느린 쪽이 와서 자기 답장을 읽는다.
    const slow = await sendHostRequest(sessionDir, { id: 'slow', kind: 'ping', at: 0 }, { timeoutMs: 2000 });
    assert.equal(slow.ok, true);
    assert.equal(slow.output, 'for-slow');
    await assert.rejects(fsp.access(hostResultPath(sessionDir, 'slow')), '읽은 뒤에는 자기 답장을 지운다');
  });

  it('안전하지 않은 id는 파일을 만들지 않고 실패로 돌려준다', async () => {
    for (const id of ['../evil', 'a/b', '', '.', '..', '.hidden', 'a b', 'x'.repeat(200)]) {
      const res = await sendHostRequest(sessionDir, { id, kind: 'ping', at: 0 }, { timeoutMs: 50 });
      assert.equal(res.ok, false, `id=${JSON.stringify(id)}`);
      assert.match(res.output, /id가 파일 이름/);
      assert.equal(res.id, id);
    }
    await assert.rejects(fsp.access(hostRequestsDir(sessionDir)), '큐 폴더조차 만들지 않는다');
    assert.equal(isSafeHostRequestId('123-456_board.1'), true);
    assert.equal(isSafeHostRequestId('a/b'), false);
  });

  it('처리기는 한 세션에 쌓인 요청을 at 순서로 처리한다', async () => {
    await fsp.mkdir(hostRequestsDir(sessionDir), { recursive: true });
    // 파일 이름 순서(a<b<c)와 at 순서(c<a<b)가 다르게 놓는다.
    const base = Date.now();
    for (const [id, at] of [['a', base + 20], ['b', base + 30], ['c', base + 10]] as const) {
      await fsp.writeFile(hostRequestPath(sessionDir, id), JSON.stringify({ id, kind: 'ping', at }));
    }
    const order: string[] = [];
    const watcher = startHostRequestHandler({
      storageRoot,
      handlers: { ping: async (req) => { order.push(req.id); await new Promise((r) => setTimeout(r, 10)); return req.id; } },
      ownsSession: async () => true,
    });
    try {
      // 처리기는 .req.json 변화로 깨어난다. 하나 더 보내 깨운다.
      const trigger = await sendHostRequest(sessionDir, { id: 'z', kind: 'ping', at: base + 40 }, { timeoutMs: 5000 });
      assert.equal(trigger.ok, true);
      for (let i = 0; i < 100 && order.length < 4; i++) await new Promise((r) => setTimeout(r, 20));
      assert.deepEqual(order, ['c', 'a', 'b', 'z']);
      for (const id of ['a', 'b', 'c']) {
        const res = JSON.parse(await fsp.readFile(hostResultPath(sessionDir, id), 'utf8'));
        assert.equal(res.output, id);
        await assert.rejects(fsp.access(hostClaimedPath(sessionDir, id)));
      }
    } finally {
      watcher.stop();
    }
  }).timeout(15000);

  it('시한이 지난 요청은 실행하지 않고 버리며, 같은 세션의 새 요청은 실행한다', async () => {
    await fsp.mkdir(hostRequestsDir(sessionDir), { recursive: true });
    const stale = Date.now() - timeoutForKind('ping') - 1000;
    await fsp.writeFile(hostRequestPath(sessionDir, 'stale'), JSON.stringify({ id: 'stale', kind: 'ping', at: stale }));
    const ran: string[] = [];
    const watcher = startHostRequestHandler({
      storageRoot,
      handlers: { ping: (req) => { ran.push(req.id); return 'pong'; } },
      ownsSession: async () => true,
    });
    try {
      const res = await sendHostRequest(sessionDir, { id: 'fresh', kind: 'ping', at: Date.now() }, { timeoutMs: 5000 });
      assert.equal(res.ok, true);
      assert.deepEqual(ran, ['fresh'], '시한이 지난 요청은 핸들러를 부르지 않는다');
      await assert.rejects(fsp.access(hostRequestPath(sessionDir, 'stale')));
      await assert.rejects(fsp.access(hostClaimedPath(sessionDir, 'stale')));
      await assert.rejects(fsp.access(hostResultPath(sessionDir, 'stale')), '답장도 쓰지 않는다');
    } finally {
      watcher.stop();
    }
  }).timeout(10000);

  it('처리기는 이름이 안전하지 않은 파일을 무시한다', async () => {
    await fsp.mkdir(hostRequestsDir(sessionDir), { recursive: true });
    const dir = hostRequestsDir(sessionDir);
    const bad = ['bad name.req.json', '.hidden.req.json', 'x.req.json.123.tmp', 'plain.json'];
    for (const name of bad) await fsp.writeFile(join(dir, name), JSON.stringify({ id: 'x', kind: 'ping', at: 0 }));
    let calls = 0;
    const watcher = startHostRequestHandler({
      storageRoot,
      handlers: { ping: () => { calls += 1; return 'pong'; } },
      ownsSession: async () => true,
    });
    try {
      const res = await sendHostRequest(sessionDir, { id: 'good', kind: 'ping', at: Date.now() }, { timeoutMs: 5000 });
      assert.equal(res.ok, true);
      await new Promise((r) => setTimeout(r, 300));
      assert.equal(calls, 1, '안전한 이름의 요청 하나만 처리한다');
      const left = (await fsp.readdir(dir)).sort();
      assert.deepEqual(left, [...bad].sort());
    } finally {
      watcher.stop();
    }
  }).timeout(10000);

  it('청소는 한도를 넘긴 답장·집은 파일·요청만 지우고 최근 파일은 둔다', async () => {
    await fsp.mkdir(hostRequestsDir(sessionDir), { recursive: true });
    const now = Date.now();
    const old = new Date(now - HOST_REQUEST_SWEEP_AGE_MS - 5000);
    const files = {
      oldRes: hostResultPath(sessionDir, 'old'),
      oldClaimed: hostClaimedPath(sessionDir, 'old'),
      oldReq: hostRequestPath(sessionDir, 'old-req'),
      newRes: hostResultPath(sessionDir, 'new'),
      newClaimed: hostClaimedPath(sessionDir, 'new'),
    };
    for (const p of Object.values(files)) await fsp.writeFile(p, '{}');
    for (const p of [files.oldRes, files.oldClaimed, files.oldReq]) await fsp.utimes(p, old, old);
    await fsp.writeFile(hostRequestPath(sessionDir, 'new-req'), '{}');
    const removed = await sweepHostRequestFiles(sessionDir, { now });
    assert.equal(removed, 3);
    await assert.rejects(fsp.access(files.oldRes));
    await assert.rejects(fsp.access(files.oldClaimed));
    await assert.rejects(fsp.access(files.oldReq)); // 한도를 넘긴 안 집힌 요청도 치운다
    await fsp.access(files.newRes);
    await fsp.access(files.newClaimed);
    await fsp.access(hostRequestPath(sessionDir, 'new-req'));
  });

  it('청소 한도는 가장 긴 시한의 두 배 이상이다', () => {
    assert.ok(HOST_REQUEST_SWEEP_AGE_MS >= 2 * timeoutForKind(HOST_AGENT_MODELS));
  });

  it('처리기는 남의 세션 요청을 집지 않는다', async () => {
    const watcher = startHostRequestHandler({
      storageRoot,
      handlers: { ping: () => 'pong' },
      ownsSession: async () => false,
    });
    try {
      const pending = sendHostRequest(sessionDir, { id: 'r4', kind: 'ping', at: 0 }, { timeoutMs: 600 });
      await new Promise((r) => setTimeout(r, 400));
      // 소유하지 않은 세션의 요청은 집히지 않고 제자리에 있다.
      await fsp.access(hostRequestPath(sessionDir, 'r4'));
      await assert.rejects(fsp.access(hostClaimedPath(sessionDir, 'r4')));
      const res = await pending;
      assert.equal(res.ok, false);
    } finally {
      watcher.stop();
    }
  }).timeout(10000);

  it('처리기가 소유한 세션의 요청에 답한다', async () => {
    const watcher = startHostRequestHandler({
      storageRoot,
      handlers: { ping: (req) => `pong:${req.id}` },
      ownsSession: async () => true,
    });
    try {
      const res = await sendHostRequest(sessionDir, { id: 'r5', kind: 'ping', at: Date.now() }, { timeoutMs: 5000 });
      assert.equal(res.ok, true);
      assert.equal(res.output, 'pong:r5');
    } finally {
      watcher.stop();
    }
  }).timeout(10000);

  it('알 수 없는 종류는 실패로 답한다', async () => {
    const watcher = startHostRequestHandler({
      storageRoot,
      handlers: {},
      ownsSession: async () => true,
    });
    try {
      const res = await sendHostRequest(sessionDir, { id: 'r6', kind: 'nope', at: Date.now() }, { timeoutMs: 5000 });
      assert.equal(res.ok, false);
      assert.match(res.output, /알 수 없는/);
    } finally {
      watcher.stop();
    }
  }).timeout(10000);

  it('timeoutForKind — agent-models는 LONG_KINDS에 들어가 30초 시한을 쓴다', () => {
    assert.equal(timeoutForKind(HOST_AGENT_MODELS), 30_000);
    assert.equal(timeoutForKind('ping'), 10_000);
  });

  it('session-reveal은 창이 새로 뜨는 동안 기다리게 긴 시한을 쓴다', () => {
    assert.equal(HOST_SESSION_REVEAL, 'session-reveal');
    assert.equal(timeoutForKind(HOST_SESSION_REVEAL), 30_000);
  });

  it('drainNow — 처리기가 켜지기 전에 놓인 요청을 집는다', async () => {
    // 닫힌 창의 보드 카드를 누르면 요청이 먼저 놓이고, 그 폴더의 창은 그 뒤에 뜬다.
    const pending = sendHostRequest(sessionDir, { id: 'early-1', kind: 'ping', at: Date.now() }, { timeoutMs: 5000 });
    await new Promise((r) => setTimeout(r, 300));
    const watcher = startHostRequestHandler({
      storageRoot,
      handlers: { ping: (req) => `pong:${req.id}` },
      ownsSession: async () => true,
    });
    try {
      watcher.drainNow();
      const res = await pending;
      assert.equal(res.ok, true, res.output);
      assert.equal(res.output, 'pong:early-1');
    } finally {
      watcher.stop();
    }
  }).timeout(10000);
});
