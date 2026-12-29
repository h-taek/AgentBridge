// 세션 탭 하나의 붙기·크기·입력 규칙(계획 4.3절·8절 '세션 탭'). snapshot·resync 출력 버림은 core 연결(src/core/link.test.ts)이 잡는다.
// 기대값은 계획 4.3절과 익스텐션 chatPanel.test.ts '입력 보관'의 경우다.
import { describe, expect, it } from 'vitest';
import type { SessionAttach } from '../../core/link';
import { decideClose, FIT_NOTIFY_MS, SessionController, type Screen, type SessionDeps } from './controller';

const flush = () => new Promise((r) => setTimeout(r, 0));

function fakeAttach(sessionId = 's1', openGen = 1) {
  const fns = { output: [] as ((b: Uint8Array, seq: number, gen: number) => void)[], reset: [] as ((a: SessionAttach) => void)[] };
  const calls: string[] = [];
  const a: SessionAttach = {
    sessionId,
    snapshot: { seq: 5, dataBase64: '' },
    cols: 80,
    rows: 24,
    running: true,
    openGen,
    onOutput: (fn) => (fns.output.push(fn), () => undefined),
    onReset: (fn) => (fns.reset.push(fn), () => undefined),
    onGone: () => () => undefined,
    ack: (seq, gen) => void calls.push(`ack ${seq}@${gen}`),
    resize: async (c, r) => void calls.push(`resize ${c}x${r}`),
    detach: async () => void calls.push('detach'),
    release: () => void calls.push('release'),
  };
  return { a, calls, emit: (seq: number) => fns.output.forEach((f) => f(new Uint8Array([seq]), seq, openGen)), reset: () => fns.reset.forEach((f) => f(a)) };
}

function setup(o: { input?: SessionDeps['input'] } = {}) {
  const log: string[] = [];
  const timers: { fn: () => void; ms: number; live: boolean }[] = [];
  const drawn: (() => void)[] = [];
  /** 참이면 snapshot 적용 완료를 시험이 부른다(applied). */
  const hold = { snapshots: false };
  const applied: (() => void)[] = [];
  const screen: Screen = {
    snapshot: (_b, _c, _r, done) => {
      log.push('snapshot');
      if (hold.snapshots) applied.push(done);
      else done?.();
    },
    output: (b, done) => {
      log.push(`output ${b[0]}`);
      drawn.push(done);
    },
    text: (line) => void log.push(`text ${line}`),
    ptySize: () => undefined,
  };
  const deps: SessionDeps = {
    attachSession: async () => fakeAttach().a,
    input: o.input ?? (async (_id, b64) => void log.push(`input ${atob(b64)}`)),
    focus: async (_id, c, r) => void log.push(`focus ${c}x${r}`),
    onReady: () => () => undefined,
    setTimeout: (fn, ms) => {
      const h = { fn, ms, live: true };
      timers.push(h);
      return h;
    },
    clearTimeout: (h) => void ((h as { live: boolean }).live = false),
  };
  const hooks = {
    assigned: (id: string) => void log.push(`assigned ${id}`),
    removed: () => void log.push('removed'),
    createFailed: (r: string) => void log.push(`createFailed ${r}`),
  };
  const texts = { openFailed: (r: string) => `open ${r}`, exited: (c: number) => `exit ${c}` };
  const fire = () => timers.filter((t) => t.live).forEach((t) => ((t.live = false), t.fn()));
  return { log, timers, drawn, deps, screen, hooks, texts, fire, hold, applied };
}

describe('세션 탭 컨트롤러', () => {
  // 잡는 결함: 가려진 탭(display:none)의 크기 변화가 session.resize로 나가 core가 이 화면 크기를 엉뚱하게 기억하거나,
  // 탭을 오가기만 해도 session.focus가 나가 사용자가 입력하던 다른 화면(VS Code)의 PTY 크기를 빼앗거나, 떼기가 두 번 나간다.
  it('resize는 보이는 동안 크기가 바뀔 때만 200ms 묶어 보내고, focus는 누르거나 초점 뒤 첫 키를 칠 때만 보낸다', async () => {
    const t = setup();
    const { a, calls } = fakeAttach();
    t.deps.attachSession = async () => a;
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 100, rows: 30 });
    c.start();
    await flush();
    c.layout(false, null);
    c.layout(false, { cols: 50, rows: 10 });
    t.fire();
    expect(calls).toEqual([]);
    c.layout(true, { cols: 120, rows: 40 });
    c.layout(true, { cols: 130, rows: 40 });
    expect(calls).toEqual([]);
    expect(t.timers.filter((x) => x.live).map((x) => x.ms)).toEqual([FIT_NOTIFY_MS]);
    t.fire();
    expect(calls).toEqual(['resize 130x40']);

    expect(t.log.filter((l) => l.startsWith('focus'))).toEqual([]);
    c.keyFocus();
    await flush();
    c.keyFocus();
    c.blurred();
    c.pointerFocus();
    await flush();
    expect(t.log.filter((l) => l.startsWith('focus'))).toEqual(['focus 130x40', 'focus 130x40']);

    // 앱 종료(beforeQuit)와 탭 닫기(몸체 정리)가 둘 다 떼어도 session.detach는 한 번이다.
    await Promise.all([c.dispose(), c.dispose()]);
    expect(calls.filter((x) => x === 'detach')).toEqual(['detach']);
  });

  // 잡는 결함: 그리기 전에 ack해 백엔드가 그리지 않은 출력을 그렸다고 세거나(4MiB 넘은 출력이 resync 없이 쌓임), ack를 빠뜨려
  // 4MiB마다 resync로 화면이 다시 그려진다.
  it('출력은 xterm이 해석한 뒤에 그 붙기 번호로 ack한다', async () => {
    const t = setup();
    const f = fakeAttach('s1', 3);
    t.deps.attachSession = async () => f.a;
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    await flush();
    f.emit(6);
    expect(f.calls).toEqual([]);
    t.drawn.shift()!();
    expect(f.calls).toEqual(['ack 6@3']);
  });

  // 잡는 결함: 메인에서 끝낸 세션을 노트북이 다시 붙으며 되살린다. 누르면 이어 열려야 하는데, 깨우는 키가 세션에 들어간다.
  it('다른 기기에서 끝난 세션은 되살리지 않고 서 있다가 누르면 이어 연다', async () => {
    const opened: unknown[] = [];
    const t = setup();
    t.deps.attachSession = async (o) => {
      opened.push('open' in o ? o.open.resume : 'create');
      return { ...fakeAttach().a, running: opened.length > 1 };
    };
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, { ...t.hooks, remote: true }, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    await flush();
    expect([c.attached, opened]).toEqual([false, [false]]);
    c.input('x');
    await flush();
    expect([c.attached, opened]).toEqual([true, [false, undefined]]);
    expect(t.log.filter((l) => l.startsWith('input'))).toEqual([]);
  });

  // 잡는 결함: 첫 snapshot 전 입력이 그릴 바탕 없이 나가거나 순서가 섞이고, 다시 붙는 중 거절된 입력이 사라지거나,
  // 끝난 프로세스가 거절한 입력을 끝없이 다시 보낸다.
  it('입력은 snapshot 뒤 하나씩 차례로 보내고, 다시 그리기 전 거절은 다음 snapshot 뒤 다시, 그린 화면의 거절은 버린다', async () => {
    const answers: ((ok: boolean) => void)[] = [];
    const sent: string[] = [];
    const t = setup({
      input: (_id, b64) =>
        new Promise((res, rej) => {
          sent.push(b64);
          answers.push((ok) => (ok ? res(undefined) : rej({ kind: 'failed', message: 'no pty' })));
        }),
    });
    let release!: (a: SessionAttach) => void;
    const f = fakeAttach();
    t.deps.attachSession = () => new Promise((r) => (release = r));
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    c.input('a');
    c.input('b');
    expect(sent).toEqual([]);
    release(f.a);
    await flush();
    expect(sent.map(atob)).toEqual(['a']);
    answers.shift()!(true);
    await flush();
    expect(sent.map(atob)).toEqual(['a', 'b']);

    // 'b'가 나간 사이 다시 열었다(resync): 거절된 'b'는 버리지 않고 새 snapshot 뒤에 다시 보낸다.
    f.reset();
    answers.shift()!(false);
    await flush();
    expect(sent.map(atob)).toEqual(['a', 'b', 'b']);
    // 지금 그린 화면에서 거절(프로세스가 끝남): 버리고 다음으로.
    answers.shift()!(false);
    c.input('c');
    await flush();
    expect(sent.map(atob)).toEqual(['a', 'b', 'b', 'c']);
  });

  // 잡는 결함: 쓰기 실패 뒤 새 snapshot을 받으려고 앞 붙기를 core에서 떼면, 이 화면이 마지막 화면일 때 core가 세션을 끝낸다.
  it('다시 그리기는 새로 붙은 뒤에 앞 붙기를 이 화면에서만 놓는다', async () => {
    const t = setup();
    const order: string[] = [];
    const first = fakeAttach();
    const second = fakeAttach();
    first.a.detach = async () => void order.push('detach first');
    first.a.release = () => void order.push('release first');
    let n = 0;
    t.deps.attachSession = async () => {
      n += 1;
      order.push(`attach ${n}`);
      return n === 1 ? first.a : second.a;
    };
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    await flush();
    c.redraw();
    await flush();
    expect(order).toEqual(['attach 1', 'attach 2', 'release first']);
    first.emit(9);
    expect(t.log).not.toContain('output 9');
  });

  // 잡는 결함: 지워진 세션을 되살린 탭이 빈 화면으로 남아 끝없이 다시 열거나, pending 탭이 보이기 전 크기 없이 세션을 만든다.
  it('지워진 세션이면 탭을 버리고, pending은 잰 크기로 만들고 세션 id를 탭에 넣는다', async () => {
    const t = setup();
    t.deps.attachSession = async () => {
      throw { kind: 'not-found', message: 'gone' };
    };
    const gone = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    gone.start();
    await flush();
    expect(t.log).toEqual(['removed']);
    expect(t.timers).toEqual([]);

    const targets: unknown[] = [];
    t.deps.attachSession = async (target) => {
      targets.push(target);
      return fakeAttach('s9').a;
    };
    const create = { workspacePath: '/ws/a', kind: 'cli' as const, harness: 'claude' as const, prompt: 'hi' };
    const fresh = new SessionController(t.deps, t.screen, { create }, t.hooks, t.texts);
    fresh.start();
    expect(targets).toEqual([]);
    fresh.layout(true, { cols: 90, rows: 33 });
    fresh.start();
    await flush();
    expect(targets).toEqual([{ create: { ...create, cols: 90, rows: 33 } }]);
    expect(t.log).toContain('assigned s9');
  });

  // 잡는 결함: 파일을 놓은 뒤 바로 친 Enter가 저장을 기다리는 경로보다 먼저 들어가, 경로 없는 지시가 제출된다.
  it('끌어 놓기가 잡은 자리가 채워질 때까지 뒤 입력은 기다리고, 빈 자리는 빠진다', async () => {
    const t = setup();
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    await flush();
    const fill = c.reserve();
    c.input('\r');
    await flush();
    expect(t.log.filter((l) => l.startsWith('input'))).toEqual([]);
    fill('@a.png ');
    await flush();
    const empty = c.reserve();
    c.input('x');
    empty('');
    await flush();
    expect(t.log.filter((l) => l.startsWith('input'))).toEqual(['input @a.png ', 'input \r', 'input x']);
  });

  // 잡는 결함: core가 다시 붙는 사이(백엔드가 다시 붙자마자 쥐고 있던 요청을 보내 세션을 다시 열기 전) 나간 입력을 core가
  // 거절하면, 화면은 '지금 그린 화면의 거절'로 보고 버려 친 글자가 사라진다.
  it('연결이 끊기면 새 snapshot까지 입력을 멈추고, 그 사이 core가 거절한 입력은 새 snapshot 뒤에 다시 보낸다', async () => {
    const answers: ((ok: boolean) => void)[] = [];
    const sent: string[] = [];
    const t = setup({
      input: (_id, b64) =>
        new Promise((res, rej) => {
          sent.push(atob(b64));
          answers.push((ok) => (ok ? res(undefined) : rej({ kind: 'failed', message: 'not attached' })));
        }),
    });
    const f = fakeAttach();
    t.deps.attachSession = async () => f.a;
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    await flush();
    c.input('a');
    expect(sent).toEqual(['a']);
    c.connectionLost();
    c.input('b');
    answers.shift()!(false);
    await flush();
    expect(sent).toEqual(['a']);
    f.reset();
    await flush();
    expect(sent).toEqual(['a', 'a']);
    answers.shift()!(true);
    await flush();
    expect(sent).toEqual(['a', 'a', 'b']);
  });

  // 잡는 결함: 초점 뒤 첫 키의 입력이 session.focus보다 먼저 나가, 그 입력이 옛 크기 주인의 PTY 크기로 처리된다.
  it('초점 뒤 첫 키의 session.focus는 그 키의 입력보다 먼저 나간다', async () => {
    const t = setup();
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 90, rows: 20 });
    c.start();
    await flush();
    c.keyFocus();
    c.input('x');
    await flush();
    expect(t.log.filter((l) => l.startsWith('focus') || l.startsWith('input'))).toEqual(['focus 90x20', 'input x']);
  });

  // 잡는 결함: 붙는 중에 탭을 닫거나 앱을 끝내면 닫기가 떼기를 기다리지 않아 앱이 떼기 전에 끝나고, 지워진 세션을 닫을 때
  // core에 쓸데없는 떼기를 보낸다.
  it('붙는 중에 닫으면 붙은 뒤 떼기까지 기다리고, 지워진 세션은 core에 떼지 않는다', async () => {
    const t = setup();
    const f = fakeAttach();
    let release!: (a: SessionAttach) => void;
    t.deps.attachSession = () => new Promise((r) => (release = r));
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    let closed = false;
    void c.dispose().then(() => (closed = true));
    await flush();
    expect(closed).toBe(false);
    release(f.a);
    await flush();
    expect(closed).toBe(true);
    expect(f.calls).toEqual(['detach']);

    const g = fakeAttach();
    t.deps.attachSession = async () => g.a;
    const removed = new SessionController(t.deps, t.screen, { sessionId: 's2' }, t.hooks, t.texts);
    removed.start();
    await flush();
    removed.onRemoved();
    await removed.dispose();
    expect(g.calls).toEqual(['release']);
  });

  // 잡는 결함: 세션 만들기가 실패한 pending 탭이 다시 만들기를 되풀이하거나, 실패를 탭 안 글로만 보여 첫 지시를 잃는다.
  it('만들기가 실패하면 다시 만들지 않고 실패를 알린다', async () => {
    const t = setup();
    t.deps.attachSession = async () => {
      throw { kind: 'failed', message: 'spawn failed' };
    };
    const c = new SessionController(
      t.deps,
      t.screen,
      { create: { workspacePath: '/ws/a', kind: 'cli', harness: 'claude', prompt: 'hi' } },
      t.hooks,
      t.texts,
    );
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    await flush();
    expect(t.log).toEqual(['createFailed spawn failed']);
    expect(t.timers).toEqual([]);
  });

  // 잡는 결함: 쓰기 실패 뒤 다시 그리기 요청이 실패하면 새 snapshot 없이(깨진 화면 위로) 보류한 입력을 보낸다.
  it('다시 그리기가 실패하면 새 snapshot을 그릴 때까지 입력을 보내지 않고 다시 한다', async () => {
    const t = setup();
    const first = fakeAttach();
    const second = fakeAttach();
    let n = 0;
    t.deps.attachSession = async () => {
      n += 1;
      if (n === 2) throw { kind: 'timeout', message: 'slow' };
      return n === 1 ? first.a : second.a;
    };
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    await flush();
    c.redraw();
    c.input('x');
    await flush();
    expect(t.log.filter((l) => l.startsWith('input'))).toEqual([]);
    t.fire();
    await flush();
    expect(t.log.filter((l) => l === 'snapshot' || l.startsWith('input'))).toEqual(['snapshot', 'snapshot', 'input x']);
  });

  // 잡는 결함: 붙는 중 첫 snapshot을 그리다 실패해 온 다시 그리기 요청이 '붙는 중'이라 버려져, 그린 화면을 믿지 못한 채 입력이 영영 잠긴다.
  it('붙는 중에 온 다시 그리기 요청은 붙기가 끝난 뒤 한 번 하고 새 snapshot 뒤에 입력을 푼다', async () => {
    const t = setup();
    const first = fakeAttach();
    const second = fakeAttach();
    let n = 0;
    t.deps.attachSession = async () => (++n === 1 ? first.a : second.a);
    const c: SessionController = new SessionController(
      t.deps,
      {
        ...t.screen,
        snapshot: (_b, _c, _r, done) => {
          t.log.push('snapshot');
          // 첫 snapshot은 쓰기에 실패해 다시 그리기를 요청한다(done은 부르지 않는다). 두 번째는 그려진다.
          if (n === 1) c.redraw();
          else done?.();
        },
      },
      { sessionId: 's1' },
      t.hooks,
      t.texts,
    );
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    c.input('x');
    await flush();
    await flush();
    expect(n).toBe(2);
    expect(t.log.filter((l) => l === 'snapshot' || l.startsWith('input'))).toEqual(['snapshot', 'snapshot', 'input x']);
    expect(first.calls).toContain('release');
  });

  // 잡는 결함: 붙는 중에 고른 탭에서 곧 떠났는데, 대기열에 남은 focus가 붙은 뒤 나가 보이지 않는 화면이 PTY 크기 주인이 된다.
  it('붙는 중 고른 탭에서 떠나면 아직 나가지 않은 focus는 거두고, 다시 고르면 보낸다', async () => {
    const t = setup();
    let release!: (a: SessionAttach) => void;
    t.deps.attachSession = () => new Promise((r) => (release = r));
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    c.selected();
    c.layout(false, null); // 떠남
    release(fakeAttach().a);
    await flush();
    expect(t.log.filter((l) => l.startsWith('focus'))).toEqual([]);
    c.layout(true, { cols: 80, rows: 24 });
    c.selected();
    await flush();
    expect(t.log.filter((l) => l.startsWith('focus'))).toEqual(['focus 80x24']);
  });

  // 잡는 결함: 붙는 중 고른 탭의 선택 focus가 focusSent를 켜 둬서, 그 뒤 친 키의 keyFocus가 그 focus를 입력용으로 올리지 못한다.
  // 탭을 떠나면 선택 focus만 거둬져 이미 쌓인 입력이 focus 없이 나간다.
  it('붙는 중 고른 탭에서 키를 친 뒤 떠나도 그 키의 focus는 남아 입력보다 먼저 나간다', async () => {
    const t = setup();
    let release!: (a: SessionAttach) => void;
    t.deps.attachSession = () => new Promise((r) => (release = r));
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    c.selected();
    c.keyFocus(); // 선택 뒤 친 키: 이 focus는 입력용이 된다
    c.input('x');
    c.layout(false, null); // 떠남
    release(fakeAttach().a);
    await flush();
    c.layout(true, { cols: 80, rows: 24 });
    await flush();
    expect(t.log.filter((l) => l.startsWith('focus') || l.startsWith('input'))).toEqual(['focus 80x24', 'input x']);
  });

  // 잡는 결함: 붙는 중에 친 첫 키는 focus를 건너뛰어 입력만 나가 이 화면이 크기 주인이 되지 못하고, 기다리는 focus가 그 사이
  // 바뀐 창 크기(resize 100×30)를 옛 크기(80×24)로 덮는다.
  it('붙는 중 첫 키의 focus는 붙은 뒤 첫 입력 앞에, 보낼 때의 창 크기로 나간다', async () => {
    const t = setup();
    let release!: (a: SessionAttach) => void;
    t.deps.attachSession = () => new Promise((r) => (release = r));
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    c.keyFocus();
    c.input('x');
    c.layout(true, { cols: 100, rows: 30 });
    release(fakeAttach().a);
    await flush();
    expect(t.log.filter((l) => l.startsWith('focus') || l.startsWith('input'))).toEqual(['focus 100x30', 'input x']);
  });

  // 잡는 결함: 다시 붙기로 받은 snapshot을 쓰기 줄에 넣자마자 입력을 풀어, 보류한 입력이 그 snapshot이 화면에 반영되기 전에 나간다.
  it('보류한 입력은 snapshot 적용이 끝난 뒤에 나간다', async () => {
    const t = setup();
    const f = fakeAttach();
    t.deps.attachSession = async () => f.a;
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    await flush();
    t.hold.snapshots = true;
    c.connectionLost();
    c.input('x');
    f.reset();
    await flush();
    expect(t.log.filter((l) => l.startsWith('input'))).toEqual([]);
    t.applied.shift()!();
    await flush();
    expect(t.log.filter((l) => l.startsWith('input'))).toEqual(['input x']);
  });

  // 잡는 결함: 붙는 중 첫 키 뒤 다른 탭으로 옮기면(크기를 잴 수 없음) focus만 버려지고 입력이 혼자 나가 이 화면이 크기 주인이
  // 되지 못한다.
  it('focus를 보낼 크기가 없으면 focus와 뒤 입력을 함께 붙잡고, 다시 보이면 그 크기로 보낸다', async () => {
    const t = setup();
    let release!: (a: SessionAttach) => void;
    t.deps.attachSession = () => new Promise((r) => (release = r));
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    c.keyFocus();
    c.input('x');
    c.layout(false, null);
    release(fakeAttach().a);
    await flush();
    expect(t.log.filter((l) => l.startsWith('focus') || l.startsWith('input'))).toEqual([]);
    c.layout(true, { cols: 120, rows: 40 });
    await flush();
    expect(t.log.filter((l) => l.startsWith('focus') || l.startsWith('input'))).toEqual(['focus 120x40', 'input x']);
  });

  // 잡는 결함: 연결이 끊긴 뒤 앞 snapshot의 적용이 끝나면 그 완료가 입력을 풀어, 다시 붙기 전 core로 입력이 나간다.
  it('연결이 끊기면 적용 중인 snapshot의 완료는 입력을 풀지 않는다', async () => {
    const t = setup();
    const f = fakeAttach();
    t.deps.attachSession = async () => f.a;
    t.hold.snapshots = true;
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    await flush();
    c.input('x');
    c.connectionLost();
    t.applied.shift()!();
    await flush();
    expect(t.log.filter((l) => l.startsWith('input'))).toEqual([]);
  });

  // 잡는 결함: 가려진 탭에서 focus가 크기를 기다리는 동안 터미널 응답(커서 위치 응답 등)까지 묶여, 하니스가 응답을 기다리며 멈춘다.
  it('focus가 크기를 기다리는 동안에도 터미널 응답은 snapshot 적용 뒤 바로 보낸다', async () => {
    const t = setup();
    let release!: (a: SessionAttach) => void;
    t.deps.attachSession = () => new Promise((r) => (release = r));
    const c = new SessionController(t.deps, t.screen, { sessionId: 's1' }, t.hooks, t.texts);
    c.layout(true, { cols: 80, rows: 24 });
    c.start();
    c.keyFocus();
    c.input('x');
    c.reply('\x1b[3;1R');
    c.layout(false, null);
    release(fakeAttach().a);
    await flush();
    expect(t.log.filter((l) => l.startsWith('focus') || l.startsWith('input'))).toEqual(['input \x1b[3;1R']);
  });

  // 잡는 결함: 다른 화면이 같은 세션을 보는데도(닫아도 세션이 안 끝남) 묻거나, 판정하지 못했는데 묻는다(spec/02 2.2절).
  it('닫기 확인은 작업 중이고 다른 화면이 없을 때만 묻는다', () => {
    const s = { shuttingDown: false, removed: false, running: true };
    expect(decideClose(s, { working: true, otherViewers: 0 })).toBe('ask');
    expect(decideClose(s, { working: true, otherViewers: 1 })).toBe('close');
    expect(decideClose(s, { working: false, otherViewers: 0 })).toBe('close');
    expect(decideClose(s, null)).toBe('close');
    expect(decideClose({ ...s, running: false }, { working: true, otherViewers: 0 })).toBe('close');
    expect(decideClose({ ...s, removed: true }, { working: true, otherViewers: 0 })).toBe('close');
  });
});
