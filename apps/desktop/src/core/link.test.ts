// core 연결의 화면 쪽 — 가짜 백엔드로 채널 메시지를 넣어 resync 문·snapshot·처리기 예외·다시 붙기를 본다(spec/03 7.3절).
// 익스텐션 apps/extension/test/coreClient.test.ts의 화면 몫 경우를 같은 기대값으로 옮겼다. 백엔드 몫은 src-tauri core_link 시험이다.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createLink, type Backend, type ChannelMessage, type SessionAttach } from './link';

const flush = () => new Promise((r) => setTimeout(r, 0));

function fake() {
  let deliver: (m: ChannelMessage) => void = () => undefined;
  const sent: { reqId: number; method: string; params: Record<string, unknown> }[] = [];
  const acks: [string, number][] = [];
  const backend: Backend = {
    subscribe: async (fn) => {
      deliver = fn;
    },
    request: async (reqId, method, params) => {
      sent.push({ reqId, method, params: params as Record<string, unknown> });
    },
    answer: async () => undefined,
    setWorkspaces: async () => ({ workspaces: [] }),
    ack: async (sessionId, seq) => {
      acks.push([sessionId, seq]);
    },
    noticeAction: async () => undefined,
  };
  const link = createLink(backend);
  return {
    link,
    sent,
    acks,
    /** 채널 메시지를 한 덩어리로(같은 작업 안에서 차례로) 넣는다. */
    push: (...ms: ChannelMessage[]) => ms.forEach((m) => deliver(m)),
    /** 그 메서드로 마지막에 보낸 요청. */
    last: (method: string) => sent.filter((s) => s.method === method).at(-1)!,
  };
}

const ready = (epoch: number): ChannelMessage => ({ type: 'state', epoch, state: 'ready', coreVersion: '0.13.0' });
const ev = (method: string, params: unknown): ChannelMessage => ({ type: 'event', epoch: 1, method, params });
const out = (sessionId: string, seq: number) => ev('session.output', { sessionId, seq, dataBase64: btoa(`#${seq}`) });
const opened = (reqId: number, seq: number): ChannelMessage => ({
  type: 'reply',
  reqId,
  result: { snapshot: { seq, dataBase64: '' }, cols: 80, rows: 24, running: true },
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
    f.link.on('session.output', (p) => log.push(`${p.sessionId}#${p.seq}`));
    f.push(ready(1));
    f.push(ev('session.resync', { sessionId: 's1' }), out('s1', 4), out('s2', 9));
    expect(log).toEqual(['s2#9']);

    // core는 snapshot 답을 보낸 순간부터 출력을 다시 보낸다 — 답과 다음 출력이 한 덩어리로 온다.
    const a = await attach(f, 5, out('s1', 5), out('s1', 6));
    a.onOutput((b, seq) => log.push(`attach ${text(b)} ${seq}`)); // 답 뒤에 건 처리기도 그 사이 출력을 받는다
    expect(a.snapshot.seq).toBe(5);
    expect(log).toEqual(['s2#9', 's1#5', 's1#6', 'attach #6 6']);
  });

  it('시한을 넘긴 session.open의 늦은 답 뒤 출력은 막고, 다시 연 답에서 연다', async () => {
    const f = fake();
    const log: string[] = [];
    f.link.on('session.output', (p) => log.push(`${p.sessionId}#${p.seq}`));
    f.push(ready(1));
    const first = f.link.attachSession({ open: { sessionId: 's1', cols: 80, rows: 24 } });
    await flush();
    f.push(failed(f.last('session.open').reqId, 'timeout'));
    await expect(first).rejects.toMatchObject({ kind: 'timeout' });
    f.push(out('s1', 6)); // 늦은 답은 백엔드가 버렸고, 그 뒤 출력이 온다
    expect(log).toEqual([]);

    const a = await attach(f, 7, out('s1', 8));
    a.onOutput((_b, seq) => log.push(`attach#${seq}`));
    expect(log).toEqual(['s1#8', 'attach#8']);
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
    f.push(ev('session.resync', { sessionId: 's1' }));
    await flush();
    f.push(opened(f.last('session.open').reqId, 7), ev('sessions.changed', { workspaceId: 'ws-1' }), out('s1', 8));
    await flush();
    expect(log).toEqual(['changed', 'gone:error']);

    const again = await attach(f, 9, ev('sessions.changed', { workspaceId: 'ws-1' }), out('s1', 10));
    again.onOutput((_b, seq) => log.push(`attach#${seq}`));
    expect(log).toEqual(['changed', 'gone:error', 'changed', 's1#10', 'attach#10']);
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
    const reopens = f.sent.filter((s) => s.method === 'session.open').slice(-2);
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

  // 잡는 결함: 출력 조각마다 ack를 백엔드로 보내 IPC가 넘치거나, 묶은 뒤 마지막 seq를 보내지 않아 그린 출력이 계속 쌓여 resync가 난다.
  it('ack는 100ms에 한 번 이하로 보내고 그 사이 마지막 seq를 뒤에 보낸다', async () => {
    const f = fake();
    f.push(ready(1));
    const a = await attach(f, 5);
    vi.useFakeTimers();
    a.ack(6);
    a.ack(7);
    a.ack(8);
    expect(f.acks).toEqual([['s1', 6]]);
    vi.advanceTimersByTime(100);
    expect(f.acks).toEqual([
      ['s1', 6],
      ['s1', 8],
    ]);
  });
});
