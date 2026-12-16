// core 연결의 화면 쪽 — 가짜 백엔드로 채널 메시지를 넣어 resync 문·snapshot·처리기 예외·다시 붙기를 본다(spec/03 7.3절).
// 익스텐션 apps/extension/test/coreClient.test.ts의 화면 몫 경우를 같은 기대값으로 옮겼다. 백엔드 몫은 src-tauri core_link 시험이다.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createLink, type Backend, type ChannelMessage, type SessionAttach } from './link';

const flush = () => new Promise((r) => setTimeout(r, 0));

function fake(subscribe?: Backend['subscribe']) {
  let deliver: (m: ChannelMessage) => void = () => undefined;
  const sent: { reqId: number; method: string; params: Record<string, unknown> }[] = [];
  const acks: [string, number, number][] = [];
  const notices: [number, string, string][] = [];
  const backend: Backend = {
    subscribe:
      subscribe ??
      (async (_doc, fn) => {
        deliver = fn;
      }),
    request: async (reqId, method, params) => {
      sent.push({ reqId, method, params: params as Record<string, unknown> });
    },
    answer: async () => undefined,
    setWorkspaces: async () => ({ workspaces: [] }),
    ack: async (sessionId, seq, openGen) => {
      acks.push([sessionId, seq, openGen]);
    },
    noticeAction: async (epoch, noticeId, actionId) => {
      notices.push([epoch, noticeId, actionId]);
    },
  };
  const link = createLink(backend);
  return {
    link,
    sent,
    acks,
    notices,
    setDeliver: (fn: (m: ChannelMessage) => void) => (deliver = fn),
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

  // 잡는 결함: 탭을 닫은(detach) 사이 진행 중이던 다시 열기가 성공해 화면 없는 세션이 core에 다시 붙고, 끝난 붙기에 처리기를 걸면
  // 쌓여 있던 출력이 나온다.
  it('detach 뒤 끝난 다시 열기는 core에서 다시 떼고, 끝난 붙기는 쌓인 출력을 넘기지 않는다', async () => {
    const f = fake();
    f.push(ready(1));
    const a = await attach(f, 5, out('s1', 6));
    f.push({ type: 'resync', sessionId: 's1' });
    await flush();
    const reopen = f.last('session.open').reqId;
    void a.detach();
    await flush();
    f.push(opened(reopen, 10));
    await flush();
    expect(f.all('session.detach')).toHaveLength(2);
    const seen: number[] = [];
    a.onOutput((_b, seq) => seen.push(seq));
    expect(seen).toEqual([]);
  });

  // 잡는 결함: 출력 조각마다 ack를 백엔드로 보내 IPC가 넘치거나, 묶은 뒤 마지막 seq를 보내지 않거나, 다시 연 뒤 앞 붙기의 큰 seq를
  // 새 PTY의 ack로 보낸다.
  it('ack는 100ms에 한 번 이하로 묶고, 다시 열면 붙기 번호와 함께 처음부터 센다', async () => {
    const f = fake();
    f.push(ready(1));
    const a = await attach(f, 5);
    vi.useFakeTimers();
    a.ack(6);
    a.ack(7);
    a.ack(8);
    expect(f.acks).toEqual([['s1', 6, 1]]);
    await vi.advanceTimersByTimeAsync(100);
    a.ack(9); // 100ms 안이라 미뤄진다
    f.push({ type: 'resync', sessionId: 's1' });
    await vi.advanceTimersByTimeAsync(0);
    f.push(opened(f.last('session.open').reqId, 3, 2));
    await vi.advanceTimersByTimeAsync(100);
    a.ack(4);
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
    f.push({ type: 'resync', sessionId: 's1' });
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
    void f.link.request('core.ping', {});
    await flush();
    expect(tries).toBe(2);
    expect(f.all('core.ping')).toHaveLength(1);
  });
});
