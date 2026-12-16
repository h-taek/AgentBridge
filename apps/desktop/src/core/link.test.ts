// core 연결의 화면 쪽 — 가짜 백엔드로 채널 메시지를 넣어 resync 문·snapshot·처리기 예외·다시 붙기를 본다(spec/03 7.3절).
// 익스텐션 apps/extension/test/coreClient.test.ts의 화면 몫 경우를 같은 기대값으로 옮겼다. 백엔드 몫은 src-tauri core_link 시험이다.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createLink, type Backend, type ChannelMessage, type SessionAttach } from './link';

const flush = () => new Promise((r) => setTimeout(r, 0));

function fake(subscribe?: Backend['subscribe'], request?: Backend['request'], generation?: Backend['generation']) {
  // 채널을 걸기 전에 넣은 메시지는 걸 때 넘긴다(백엔드는 채널을 걸면 지금 상태부터 보낸다).
  const early: ChannelMessage[] = [];
  let deliver: (m: ChannelMessage) => void = (m) => early.push(m);
  const setDeliver = (fn: (m: ChannelMessage) => void) => {
    deliver = fn;
    early.splice(0).forEach(fn);
  };
  const sent: { reqId: number; method: string; params: Record<string, unknown> }[] = [];
  const acks: [string, number, number][] = [];
  const notices: [number, string, string][] = [];
  const lates: [number, string, number][] = [];
  const backend: Backend = {
    generation: generation ?? (async () => 1),
    subscribe:
      subscribe ??
      (async (_generation, fn) => {
        setDeliver(fn);
      }),
    request:
      request ??
      (async (_generation, reqId, method, params) => {
        sent.push({ reqId, method, params: params as Record<string, unknown> });
      }),
    answer: async () => undefined,
    setWorkspaces: async () => ({ workspaces: [] }),
    ack: async (_generation, sessionId, seq, openGen) => {
      acks.push([sessionId, seq, openGen]);
    },
    noticeAction: async (_generation, epoch, noticeId, actionId) => {
      notices.push([epoch, noticeId, actionId]);
    },
    detachLate: async (_generation, epoch, sessionId, openGen) => {
      lates.push([epoch, sessionId, openGen]);
    },
  };
  const link = createLink(backend);
  return {
    link,
    sent,
    acks,
    notices,
    lates,
    setDeliver,
    /** 채널 메시지를 한 덩어리로(같은 작업 안에서 차례로) 넣는다. */
    push: (...ms: ChannelMessage[]) => ms.forEach((m) => deliver(m)),
    /** 그 메서드로 보낸 요청들. */
    all: (method: string) => sent.filter((s) => s.method === method),
    /** 그 메서드로 마지막에 보낸 요청. */
    last: (method: string) => sent.filter((s) => s.method === method).at(-1)!,
  };
}

const ready = (epoch: number): ChannelMessage => ({ type: 'state', epoch, state: 'ready', coreVersion: '0.13.0' });
const ev = (method: string, params: unknown, epoch = 1): ChannelMessage => ({ type: 'event', epoch, method, params });
const out = (sessionId: string, seq: number) => ev('session.output', { sessionId, seq, dataBase64: btoa(`#${seq}`) });
const opened = (reqId: number, seq: number, openGen = 1): ChannelMessage => ({
  type: 'reply',
  reqId,
  result: { snapshot: { seq, dataBase64: '' }, cols: 80, rows: 24, running: true },
  openGen,
});
const failed = (reqId: number, kind: string): ChannelMessage => ({ type: 'error', reqId, error: { kind, message: kind } });

/** session.open으로 붙는다. 답 덩어리는 `after`(답 바로 뒤에 같이 온 메시지)와 함께 넣는다. */
async function attach(f: ReturnType<typeof fake>, seq: number, ...after: ChannelMessage[]): Promise<SessionAttach> {
  const attaching = f.link.attachSession({ open: { sessionId: 's1', cols: 80, rows: 24 } });
  await flush();
  f.push(opened(f.last('session.open').reqId, seq), ...after);
  return attaching;
}

const text = (b: Uint8Array) => new TextDecoder().decode(b);

describe('core link (화면 쪽)', () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('resync를 받은 세션의 출력은 session.open 답까지 버리고, 답 바로 뒤 출력은 snapshot 다음에 넘긴다', async () => {
    const f = fake();
    const log: string[] = [];
    const raw: string[] = [];
    f.link.on('session.output', (p) => {
      raw.push(`${p.sessionId}#${p.seq}`);
      if (p.sessionId !== 's1') log.push(`${p.sessionId}#${p.seq}`);
    });
    f.push(ready(1));
    f.push(ev('session.resync', { sessionId: 's1' }), out('s1', 4), out('s2', 9));

    // core는 snapshot 답을 보낸 순간부터 출력을 다시 보낸다 — 답과 다음 출력이 한 덩어리로 온다.
    const a = await attach(f, 5, out('s1', 5), out('s1', 6));
    log.push(`snapshot#${a.snapshot.seq}`);
    a.onOutput((b, seq) => log.push(`s1#${seq} ${text(b)}`)); // 답 뒤에 건 처리기도 그 사이 출력을 받는다
    expect(log).toEqual(['s2#9', 'snapshot#5', 's1#6 #6']);
    expect(raw).toEqual(['s2#9', 's1#5', 's1#6']);
  });

  it('시한을 넘긴 session.open의 늦은 답은 snapshot을 넘기지 않고 출력을 막으며, 다시 연 답에서 연다', async () => {
    const f = fake();
    const log: string[] = [];
    f.link.on('session.output', (p) => log.push(`${p.sessionId}#${p.seq}`));
    f.push(ready(1));
    const first = f.link.attachSession({ open: { sessionId: 's1', cols: 80, rows: 24 } });
    await flush();
    const late = f.last('session.open').reqId;
    f.push(failed(late, 'timeout'));
    await expect(first).rejects.toMatchObject({ kind: 'timeout' });
    f.push(opened(late, 5), out('s1', 6)); // 늦은 답과 바로 뒤 출력
    expect(log).toEqual([]);

    const a = await attach(f, 7, out('s1', 8));
    log.push(`snapshot#${a.snapshot.seq}`);
    a.onOutput((_b, seq) => log.push(`attach#${seq}`));
    expect(log).toEqual(['s1#8', 'snapshot#7', 'attach#8']);
  });

  it('이벤트·snapshot 처리기가 던져도 같은 덩어리의 뒤 줄을 잃지 않고, 그 세션 출력은 막는다', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined);
    const f = fake();
    const log: string[] = [];
    f.link.on('sessions.changed', () => {
      throw new Error('처리기 고장');
    });
    f.link.on('sessions.changed', () => log.push('changed'));
    f.link.on('session.output', (p) => log.push(`${p.sessionId}#${p.seq}`));
    f.push(ready(1));
    const a = await attach(f, 5);
    a.onReset(() => {
      throw new Error('그리기 고장');
    });
    a.onGone((reason) => log.push(`gone:${reason}`));
    const ping = f.link.request('core.ping', {});
    await flush();
    f.push(ev('session.resync', { sessionId: 's1' }));
    await flush();
    f.push(
      opened(f.last('session.open').reqId, 7),
      ev('sessions.changed', { workspaceId: 'ws-1' }),
      out('s1', 8),
      { type: 'reply', reqId: f.last('core.ping').reqId, result: {} },
    );
    await ping;
    await flush();
    expect(log).toEqual(['changed', 'gone:error']);
    // 끝난 붙기는 core에서도 뗀다(늦게 붙었을 수 있는 화면 없는 세션을 남기지 않는다).
    expect(f.last('session.detach').params).toEqual({ sessionId: 's1' });
    f.push({ type: 'reply', reqId: f.last('session.detach').reqId, result: {} });

    const again = await attach(f, 9, ev('sessions.changed', { workspaceId: 'ws-1' }), out('s1', 10));
    log.push(`snapshot#${again.snapshot.seq}`);
    again.onOutput((_b, seq) => log.push(`attach#${seq}`));
    expect(log).toEqual(['changed', 'gone:error', 'changed', 's1#10', 'snapshot#9', 'attach#10']);
  });

  // 잡는 결함: core가 죽거나 바뀌어 다시 붙은 뒤 열려 있던 세션 탭이 옛 snapshot에 머물러 출력이 끊기거나, 그 사이 지워진 세션의
  // 탭이 영영 빈 채로 남는다(spec/03 2.3절).
  it('다시 붙으면 열린 세션을 다시 열어 새 snapshot을 넘기고, 지워진 세션은 끝났다고 알린다', async () => {
    const f = fake();
    const log: string[] = [];
    f.link.onReady((r) => log.push(`ready ${r.epoch} ${r.reconnected}`));
    f.push(ready(1));
    const a = await attach(f, 5);
    a.onReset((x) => log.push(`reset ${x.snapshot.seq}`));
    a.onOutput((_b, seq) => log.push(`out#${seq}`));
    const gone = f.link.attachSession({ open: { sessionId: 's2', cols: 100, rows: 30 } });
    await flush();
    f.push(opened(f.last('session.open').reqId, 3));
    const b = await gone;
    b.onGone((reason) => log.push(`gone ${reason}`));

    f.push({ type: 'state', epoch: 1, state: 'connecting' }, ready(2));
    await flush();
    const reopens = f.all('session.open').slice(-2);
    expect(reopens.map((s) => s.params)).toEqual([
      { sessionId: 's1', cols: 80, rows: 24 },
      { sessionId: 's2', cols: 100, rows: 30 },
    ]);
    f.push(opened(reopens[0].reqId, 20), failed(reopens[1].reqId, 'not-found'), out('s1', 20), out('s1', 21));
    await flush();
    expect(log).toEqual(['ready 1 false', 'ready 2 true', 'reset 20', 'out#21', 'gone not-found']);
  });

  // 잡는 결함: 백엔드가 그리지 않은 출력 4MiB를 넘겨 버렸다고 알린(resync) 세션을 다시 열지 않아, 그 탭의 출력이 영영 멈춘다.
  it('백엔드의 resync를 받으면 그 세션 출력을 막고 다시 연다', async () => {
    const f = fake();
    const log: string[] = [];
    f.push(ready(1));
    const a = await attach(f, 5);
    a.onReset((x) => log.push(`reset ${x.snapshot.seq}`));
    a.onOutput((_b, seq) => log.push(`out#${seq}`));
    f.push({ type: 'resync', sessionId: 's1' }, out('s1', 9));
    await flush();
    f.push(opened(f.last('session.open').reqId, 12), out('s1', 13));
    expect(log).toEqual(['reset 12', 'out#13']);
  });

  // 잡는 결함: 로컬 resync와 core resync가 겹쳐 같은 세션을 두 번 열고, 먼저 온 답이 문을 열어 그 뒤 출력이 새 snapshot 앞에 온다.
  it('두 resync가 겹치면 한 번만 다시 열고, 출력은 새 snapshot 뒤에 온다', async () => {
    const f = fake();
    const log: string[] = [];
    f.push(ready(1));
    const a = await attach(f, 5);
    a.onReset((x) => log.push(`reset ${x.snapshot.seq}`));
    a.onOutput((_b, seq) => log.push(`out#${seq}`));
    f.push({ type: 'resync', sessionId: 's1' });
    await flush();
    f.push(ev('session.resync', { sessionId: 's1' }));
    await flush();
    expect(f.all('session.open')).toHaveLength(2); // 처음 붙기 + 다시 열기 하나
    f.push(opened(f.last('session.open').reqId, 10), out('s1', 11));
    expect(log).toEqual(['reset 10', 'out#11']);
  });

  // 잡는 결함: 탭을 닫은(detach) 사이 진행 중이던 다시 열기가 core에서 detach보다 늦게 처리돼 화면 없는 세션이 다시 붙고,
  // 끝난 붙기에 처리기를 걸면 쌓여 있던 출력이 나온다.
  it('다시 여는 중 detach는 그 open의 답 뒤에 core에서 떼고, 끝난 붙기는 쌓인 출력을 넘기지 않는다', async () => {
    const f = fake();
    f.push(ready(1));
    const a = await attach(f, 5, out('s1', 6));
    f.push({ type: 'resync', sessionId: 's1' });
    await flush();
    const reopen = f.last('session.open').reqId;
    void a.detach();
    await flush();
    expect(f.all('session.detach')).toHaveLength(0); // 진행 중인 open의 답 뒤에 뗀다
    f.push(opened(reopen, 10));
    await flush();
    expect(f.all('session.detach')).toHaveLength(1);
    const seen: number[] = [];
    a.onOutput((_b, seq) => seen.push(seq));
    expect(seen).toEqual([]);
  });

  // 잡는 결함: 출력 조각마다 ack를 백엔드로 보내 IPC가 넘치거나, 묶은 뒤 마지막 seq를 보내지 않거나, 다시 연 뒤 앞 붙기의 큰 seq를
  // 새 PTY의 ack로 보낸다(다시 연 뒤에 끝난 앞 출력의 그리기 완료 포함).
  it('ack는 100ms에 한 번 이하로 묶고, 다시 열면 붙기 번호와 함께 처음부터 센다', async () => {
    const f = fake();
    f.push(ready(1));
    const a = await attach(f, 5);
    const drawn: [number, number][] = [];
    a.onOutput((_b, seq, openGen) => drawn.push([seq, openGen]));
    f.push(out('s1', 10));
    vi.useFakeTimers();
    a.ack(6, 1);
    a.ack(7, 1);
    a.ack(8, 1);
    expect(f.acks).toEqual([['s1', 6, 1]]);
    await vi.advanceTimersByTimeAsync(100);
    a.ack(9, 1); // 100ms 안이라 미뤄진다
    f.push({ type: 'resync', sessionId: 's1' });
    await vi.advanceTimersByTimeAsync(0);
    f.push(opened(f.last('session.open').reqId, 3, 2));
    await vi.advanceTimersByTimeAsync(100);
    const [seq, openGen] = drawn[0];
    a.ack(seq, openGen); // 다시 열기 전에 넘긴 출력을 이제 다 그렸다
    a.ack(4, a.openGen);
    expect(f.acks).toEqual([
      ['s1', 6, 1],
      ['s1', 8, 1],
      ['s1', 4, 2],
    ]);
  });

  // 잡는 결함: 다시 열 때 처음 붙은 크기를 써서, 그 뒤 창 크기가 바뀐 화면이 크기 주인이 되면 PTY가 옛 크기로 돌아간다.
  it('다시 열기는 resize·focus로 보낸 마지막 크기를 쓴다', async () => {
    const f = fake();
    f.push(ready(1));
    const a = await attach(f, 5);
    void a.resize(100, 30);
    await flush();
    expect(f.last('session.resize').params).toEqual({ sessionId: 's1', cols: 100, rows: 30 });
    void f.link.request('session.focus', { sessionId: 's1', cols: 120, rows: 40 });
    f.push({ type: 'reply', reqId: f.last('session.resize').reqId, result: {} });
    await flush();
    f.push({ type: 'resync', sessionId: 's1' }, { type: 'reply', reqId: f.last('session.focus').reqId, result: {} });
    await flush();
    expect(f.last('session.open').params).toEqual({ sessionId: 's1', cols: 120, rows: 40 });
  });

  // 잡는 결함: 준비 전에 온 알림의 처리기가 그 알림을 낸 연결을 알 길이 없어(conn().epoch는 앞 연결 값) 단추를 엉뚱한 epoch로 보내,
  // 맞는 연결이 ready가 돼도 단추가 버려지거나 지난 연결의 단추가 다음 core로 간다.
  it('이벤트 처리기는 그 이벤트를 낸 연결의 epoch를 받아 알림 단추에 쓴다', async () => {
    const f = fake();
    f.link.on('notice', (n, epoch) => f.link.noticeAction(epoch, n.noticeId, 'reinstall'));
    f.push(ev('notice', { noticeId: 'n1', kind: 'hook-failed', message: 'm' }, 3));
    await flush();
    expect(f.link.conn().epoch).toBe(0);
    expect(f.notices).toEqual([[3, 'n1', 'reinstall']]);
  });

  // 잡는 결함: 채널 등록(core_link_subscribe)이 실패하면 답을 받을 곳이 없어 그 뒤 요청이 영영 끝나지 않는다.
  it('채널 등록이 실패하면 요청을 바로 unavailable로 끝내고, 다시 등록된 뒤에만 보낸다', async () => {
    let tries = 0;
    const f = fake(async (_doc, fn) => {
      if (++tries === 1) throw { kind: 'io', message: '채널 실패' };
      f.setDeliver(fn);
    });
    await expect(f.link.request('core.ping', {})).rejects.toMatchObject({ kind: 'unavailable' });
    await expect(f.link.request('core.ping', {})).rejects.toMatchObject({ kind: 'unavailable' }); // 다시 등록을 시작한다
    expect(f.sent).toEqual([]);
    await flush();
    void f.link.request('core.ping', {}).catch(() => undefined);
    await flush();
    expect(tries).toBe(2);
    expect(f.all('core.ping')).toHaveLength(1);
  });

  // 잡는 결함: 다시 열기 답과 새 resync가 한 덩어리로 오면 '다시 여는 중' 표시가 아직 남아 두 번째 다시 열기를 놓쳐, 그 세션 출력이 영영 막힌다.
  it('다시 열기 답 바로 뒤의 resync는 다시 연다', async () => {
    const f = fake();
    const log: string[] = [];
    f.push(ready(1));
    const a = await attach(f, 5);
    a.onOutput((_b, seq) => log.push(`out#${seq}`));
    f.push({ type: 'resync', sessionId: 's1' });
    await flush();
    f.push(opened(f.last('session.open').reqId, 10), { type: 'resync', sessionId: 's1' }, out('s1', 11));
    await flush();
    expect(f.all('session.open')).toHaveLength(3);
    f.push(opened(f.last('session.open').reqId, 12), out('s1', 13));
    expect(log).toEqual(['out#13']);
  });

  // 잡는 결함: 다시 열기가 끊김으로 실패한 답과 새 ready가 한 덩어리로 오면 '다시 여는 중' 표시가 남아, 다시 붙은 뒤 그 세션을 열지 않는다.
  it('끊김 실패 바로 뒤의 새 ready는 다시 연다', async () => {
    const f = fake();
    f.push(ready(1));
    await attach(f, 5);
    f.push({ type: 'resync', sessionId: 's1' });
    await flush();
    f.push(failed(f.last('session.open').reqId, 'disconnected'), { type: 'state', epoch: 1, state: 'connecting' }, ready(2));
    await flush();
    expect(f.all('session.open')).toHaveLength(3);
  });

  // 잡는 결함: 공개 request로 session.open·create·detach를 보내 세션별 순서(붙기·다시 열기·떼기)를 우회한다.
  it('세션 붙기·떼기 요청은 공개 request로 보낼 수 없다', async () => {
    const f = fake();
    f.push(ready(1));
    for (const [method, params] of [
      ['session.open', { sessionId: 's1', cols: 80, rows: 24 }],
      ['session.create', { workspacePath: '/w', kind: 'shell', cols: 80, rows: 24 }],
      ['session.detach', { sessionId: 's1' }],
    ] as const) {
      // @ts-expect-error 형으로도 막는다
      await expect(f.link.request(method, params)).rejects.toMatchObject({ kind: 'invalid' });
    }
    await flush();
    expect(f.sent).toEqual([]);
  });

  // 잡는 결함: 다시 여는 사이 보낸 resize가 진행 중인 open보다 먼저 core에 닿아, 늦게 처리된 open의 옛 크기가 최신 크기를 덮는다.
  it('다시 여는 중 보낸 resize는 그 open의 답 뒤에 보낸다', async () => {
    const f = fake();
    f.push(ready(1));
    const a = await attach(f, 5);
    f.push({ type: 'resync', sessionId: 's1' });
    await flush();
    void a.resize(100, 30);
    await flush();
    expect(f.all('session.resize')).toHaveLength(0);
    f.push(opened(f.last('session.open').reqId, 10));
    await flush();
    expect(f.last('session.resize').params).toEqual({ sessionId: 's1', cols: 100, rows: 30 });
  });

  // 잡는 결함: 백엔드에서 채널이 죽어 등록이 풀렸는데 화면이 채널을 다시 걸지 않아, 그 뒤 요청의 답이 영영 오지 않는다.
  it('백엔드가 요청을 받지 않으면 unavailable로 끝내고 다음 요청 전에 채널을 다시 건다', async () => {
    let subscribes = 0;
    let refuse = true;
    const f = fake(
      async (_generation, fn) => {
        subscribes++;
        f.setDeliver(fn);
      },
      async (_generation, reqId, method, params) => {
        if (refuse) throw { kind: 'unavailable', message: '이 문서의 채널이 걸려 있지 않다' };
        f.sent.push({ reqId, method, params: params as Record<string, unknown> });
      },
    );
    f.push(ready(1));
    await expect(f.link.request('core.ping', {})).rejects.toMatchObject({ kind: 'unavailable' });
    refuse = false;
    await expect(f.link.request('core.ping', {})).rejects.toMatchObject({ kind: 'unavailable' });
    await flush();
    expect(subscribes).toBe(2);
    void f.link.request('core.ping', {}).catch(() => undefined);
    await flush();
    expect(f.all('core.ping')).toHaveLength(1);
  });

  // 잡는 결함: resize를 대기열에 넣을 때 크기를 기억하고 앞의 open이 실행하며 그 값을 덮어, 'open(100열) 직후 resize(140열)' 뒤
  // 다시 열기가 100열로 연다.
  it('다시 열기는 대기열이 실제로 보낸 마지막 크기를 쓴다', async () => {
    const f = fake();
    f.push(ready(1));
    const attaching = f.link.attachSession({ open: { sessionId: 's1', cols: 100, rows: 30 } });
    void f.link.request('session.resize', { sessionId: 's1', cols: 140, rows: 40 });
    await flush();
    f.push(opened(f.last('session.open').reqId, 5));
    await attaching;
    await flush();
    f.push({ type: 'reply', reqId: f.last('session.resize').reqId, result: {} }, { type: 'resync', sessionId: 's1' });
    await flush();
    expect(f.last('session.open').params).toEqual({ sessionId: 's1', cols: 140, rows: 40 });
  });

  // 잡는 결함: 시한으로 끝난 open의 늦은 성공을 떼는 detach가 그 세션의 차례 밖에서 나가, 그 사이 새 탭이 연 세션까지 뗀다.
  it('늦게 성공한 open은 그 세션 차례에서, 붙은 화면이 없을 때만 떼 달라고 한다', async () => {
    const f = fake();
    f.push(ready(1));
    const attaching = f.link.attachSession({ open: { sessionId: 's1', cols: 80, rows: 24 } });
    await flush();
    f.push({ type: 'late', epoch: 1, sessionId: 's1', openGen: 3 }, { type: 'late', epoch: 1, sessionId: 's2', openGen: 4 });
    await flush();
    expect(f.lates).toEqual([[1, 's2', 4]]);
    f.push(opened(f.last('session.open').reqId, 5, 5));
    await attaching;
    await flush();
    expect(f.lates).toEqual([[1, 's2', 4]]);
  });

  // 잡는 결함: 세대를 받은 뒤 채널을 걸기 전에 세대가 바뀌면(첫 로드) 등록이 지난 세대로 거절돼 그 문서의 요청이 모두 버려진다.
  it('지난 세대로 거절되면 세대를 다시 받아 한 번 다시 걸고 그 요청을 다시 보낸다', async () => {
    let gen = 1;
    let lagging = false;
    const stale = { kind: 'unavailable', message: '지난 문서 세대다', data: { reason: 'generation' } };
    const subscribed: number[] = [];
    const f = fake(
      async (g, fn) => {
        subscribed.push(g);
        if (g !== gen) throw stale;
        f.setDeliver(fn);
      },
      async (g, reqId, method, params) => {
        if (g !== gen) throw stale;
        f.sent.push({ reqId, method, params: params as Record<string, unknown> });
      },
      async () => (lagging ? gen - 1 : gen),
    );
    gen = 2; // 세대를 받은 뒤 채널을 걸기 전에 바뀐다(첫 로드)
    void f.link.request('core.ping', {}).catch(() => undefined);
    await flush();
    expect(subscribed).toEqual([1, 2]);
    expect(f.all('core.ping')).toHaveLength(1);
    gen = 3; // 등록 뒤에 바뀐다: 요청이 거절되면 다시 걸고 다시 보낸다
    void f.link.request('core.ping', {}).catch(() => undefined);
    await flush();
    expect(subscribed).toEqual([1, 2, 3]);
    expect(f.all('core.ping')).toHaveLength(2);
    gen = 5; // 다시 받은 세대도 늘 지난 것이면 거듭 걸지 않고 끝낸다
    lagging = true;
    await expect(f.link.request('core.ping', {})).rejects.toMatchObject({ kind: 'unavailable' });
    expect(subscribed).toEqual([1, 2, 3, 4, 4]);
  });
  // 잡는 결함: 가려진 탭의 fit 값(0열·0행)이 resize·focus로 나가 PTY가 0칸이 되거나, core가 거절한 크기를 기억해 다시 열기가
  // 그 크기로 연다.
  it('1보다 작은 크기는 보내지 않고, 거절된 크기는 다시 열기에 쓰지 않는다', async () => {
    const f = fake();
    f.push(ready(1));
    const a = await attach(f, 5);
    await a.resize(0, 24);
    await f.link.request('session.focus', { sessionId: 's1', cols: 120, rows: 0 });
    expect(f.all('session.resize')).toHaveLength(0);
    expect(f.all('session.focus')).toHaveLength(0);

    const rejected = a.resize(100, 30);
    await flush();
    f.push(failed(f.last('session.resize').reqId, 'invalid'));
    await expect(rejected).rejects.toMatchObject({ kind: 'invalid' });
    f.push({ type: 'resync', sessionId: 's1' });
    await flush();
    expect(f.last('session.open').params).toEqual({ sessionId: 's1', cols: 80, rows: 24 });
  });

  // 잡는 결함: 세대가 바뀌어 다시 등록하면 백엔드가 core에 새로 붙어 앞 세대에서 접수된 요청의 답이 오지 않는데, 그 요청이
  // 끝나지 않아 그 세션의 차례(open 뒤 resize·detach)가 영영 멈춘다.
  it('새 세대로 다시 등록하면 앞 세대에서 접수된 요청을 disconnected로 끝내 세션 차례가 이어진다', async () => {
    let gen = 1;
    const stale = { kind: 'unavailable', message: '지난 문서 세대다', data: { reason: 'generation' } };
    const f = fake(
      async (g, fn) => {
        if (g !== gen) throw stale;
        f.setDeliver(fn);
      },
      async (g, reqId, method, params) => {
        if (g !== gen) throw stale;
        f.sent.push({ reqId, method, params: params as Record<string, unknown> });
      },
      async () => gen,
    );
    f.push(ready(1));
    const attaching = f.link.attachSession({ open: { sessionId: 's1', cols: 80, rows: 24 } }).catch((e: unknown) => e);
    void f.link.request('session.resize', { sessionId: 's1', cols: 100, rows: 30 }).catch(() => undefined);
    await flush();
    expect(f.all('session.open')).toHaveLength(1);
    gen = 2; // 다시 불러오기 등으로 세대가 바뀌었다
    void f.link.request('core.ping', {}).catch(() => undefined);
    await flush();
    expect(await attaching).toMatchObject({ kind: 'disconnected' });
    await flush();
    expect(f.all('session.resize')).toHaveLength(1);
  });
});
