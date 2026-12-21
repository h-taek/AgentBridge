import { createRoot, createSignal } from 'solid-js';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { SessionListItem } from '@agentbridge/ui/protocol';

const request = vi.fn();
vi.mock('../../core/client', () => ({ request: (...a: unknown[]) => request(...a) }));

import { createPicker, type Picked } from './picker';

const session = (id: string, over: Partial<SessionListItem> = {}): SessionListItem =>
  ({ sessionId: id, model: 'claude', running: true, cwd: '/repo', activity: 'idle', ...over }) as SessionListItem;
const picked = (selector = 'p'): Picked => ({
  el: { line: 1, lineIsAncestor: false, selector, tag: 'p', text: 'x' },
  rect: { x: 0, y: 0, w: 1, h: 1 },
  nav: 1,
});

function setup(initial: SessionListItem[] = [session('a'), session('b')], check?: () => string | null) {
  return createRoot((dispose) => {
    const [candidates, setCandidates] = createSignal(initial);
    const modes: boolean[] = [];
    const p = createPicker({
      candidates,
      ready: () => true,
      onMode: (agent) => modes.push(agent),
      build: (s, el, note) => `${s.sessionId}|${el.selector}|${note}`,
      check,
    });
    return { p, setCandidates, modes, dispose };
  });
}

beforeEach(() => request.mockReset());

describe('createPicker', () => {
  // 잡는 결함: 세션을 고르지 않고 에이전트 모드에 들어가거나, 보낼 세션이 없는데 모드 단추가 눌린다(spec/02 5.2절).
  it('asks for a session before entering agent mode, and does nothing without candidates', () => {
    const { p, modes, dispose } = setup();
    p.toggle();
    expect(p.picker()).toBe('modal');
    expect(p.agent()).toBe(false);
    p.choose('b', true);
    expect(p.agent()).toBe(true);
    expect(p.picker()).toBe('');
    expect(modes).toEqual([true]);
    p.toggle(); // 이미 고른 세션이 있으면 선택 창 없이 끈다
    expect(p.agent()).toBe(false);
    p.toggle(); // 고른 세션이 있으면 바로 켠다
    expect(p.agent()).toBe(true);
    dispose();

    const empty = setup([]);
    empty.p.toggle();
    expect(empty.p.picker()).toBe('');
    expect(empty.p.agent()).toBe(false);
    empty.dispose();
  });

  // 잡는 결함: 고른 세션이 끝났는데 에이전트 모드가 켜진 채 남아 없는 세션으로 보낸다(spec/02 5.2절 '후보에서 빠지면 읽기 모드').
  it('returns to read mode when the chosen session leaves the candidates', () => {
    const { p, setCandidates, modes, dispose } = setup();
    p.choose('a', true);
    p.pick(picked());
    expect(p.panelOpen()).toBe(true);
    setCandidates([session('b')]);
    expect(p.agent()).toBe(false);
    expect(p.panelOpen()).toBe(false);
    expect(p.sessionId()).toBe('');
    expect(modes).toEqual([true, false]);
    dispose();
  });

  // 잡는 결함: 전송이 실패했는데 패널이 닫혀 쓰던 글이 사라진다. 성공하면 패널이 열려 있다(spec/02 5.2절).
  it('keeps the panel and shows the error when sending fails, closes it on success', async () => {
    const { p, dispose } = setup();
    p.choose('a', true);
    p.pick(picked('h1'));
    request.mockRejectedValueOnce(new Error('x'));
    await p.send('고쳐');
    expect(p.panelOpen()).toBe(true);
    expect(p.warn()).not.toBe('');
    expect(p.sending()).toBe(false);

    request.mockResolvedValueOnce({});
    await p.send('고쳐');
    expect(request).toHaveBeenLastCalledWith('session.sendPrompt', { sessionId: 'a', text: 'a|h1|고쳐' });
    expect(p.panelOpen()).toBe(false);
    dispose();
  });

  // 잡는 결함: 패널이 열린 채 다른 요소를 짚었을 때 앞 요소의 늦은 보내기 답이 새 패널을 닫는다.
  it('ignores the late answer of a previous element when a new one was picked', async () => {
    const { p, dispose } = setup();
    p.choose('a', true);
    p.pick(picked('first'));
    let finish!: (v: unknown) => void;
    request.mockReturnValueOnce(new Promise((resolve) => (finish = resolve)));
    const sending = p.send('x');
    p.pick(picked('second'));
    finish({});
    await sending;
    expect(p.panelOpen()).toBe(true);
    expect(p.picked()?.el.selector).toBe('second');
    expect(p.sending()).toBe(false);
    dispose();
  });

  // 잡는 결함: 끝난 세션으로 보내려다 core 오류가 나거나, 확인되지 않은 이동의 요소가 직전 페이지 경로로 간다.
  it('refuses to send to a closed session or when the host check fails', async () => {
    const { p, setCandidates, dispose } = setup();
    p.choose('a', true);
    p.pick(picked());
    setCandidates([session('a', { running: false }), session('b')]);
    await p.send('x');
    expect(request).not.toHaveBeenCalled();
    expect(p.warn()).not.toBe('');
    dispose();

    const checked = setup(undefined, () => '확인 중');
    checked.p.choose('a', true);
    checked.p.pick(picked());
    await checked.p.send('x');
    expect(request).not.toHaveBeenCalled();
    expect(checked.p.warn()).toBe('확인 중');
    expect(checked.p.panelOpen()).toBe(true);
    checked.dispose();
  });

  // 잡는 결함: Esc가 한 번에 여러 겹을 닫는다(선택 창 → 패널 → 모드 순으로 하나씩). 패널을 닫으면 과녁도 함께 꺼진다(spec/02 6.3절).
  it('closes one layer per escape', () => {
    const { p, dispose } = setup();
    p.choose('a', true);
    p.pick(picked());
    p.openDrop();
    p.escape();
    expect([p.picker(), p.panelOpen(), p.agent()]).toEqual(['', true, true]);
    p.escape();
    expect([p.panelOpen(), p.agent()]).toEqual([false, false]);
    p.setAgent(true);
    p.escape();
    expect(p.agent()).toBe(false);
    dispose();
  });
});
