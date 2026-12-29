// 모니터 탭이 열린 워크스페이스를 core에 알리기(watching.ts). core 연결은 가짜다.
import { createStore } from 'solid-js/store';
import { describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({ request: vi.fn(), ready: [] as Array<() => void> }));
const [state, setState] = createStore({
  workspaces: [] as { workspaceId: string | null; groups: Record<string, { tabs: { kind: string }[] }> }[],
});

vi.mock('../../core/client', () => ({
  request: (...a: unknown[]) => (m.request(...a), Promise.resolve({})),
  onReady: (fn: () => void) => (m.ready.push(fn), () => undefined),
}));
vi.mock('../../state/store', () => ({ state }));

const { startMonitorWatching } = await import('./watching');

const ws = (workspaceId: string | null, kinds: string[]) => ({ workspaceId, groups: { g: { tabs: kinds.map((kind) => ({ kind })) } } });
const calls = () => m.request.mock.calls.map(([method, p]) => `${method} ${(p as { workspaceId: string }).workspaceId}`);

describe('monitor watching', () => {
  // 잡는 결함: 모니터 탭을 닫거나 그 워크스페이스를 닫아도 core에 닫기를 보내지 않아 갱신 명령이 계속 돈다. core에 다시 붙은
  // 뒤(앱을 다시 열거나 core가 바뀐 뒤) 열린 탭을 다시 알리지 않아 갱신이 멈춘다. id 없는 워크스페이스로 요청한다.
  it('opens for workspaces with a monitor tab, closes when it goes, and reopens after reconnect', () => {
    setState('workspaces', [ws('w1', ['session', 'monitor']), ws('w2', ['editor']), ws(null, ['monitor'])]);
    const stop = startMonitorWatching();
    expect(calls()).toEqual(['monitor.open w1']);

    m.request.mockClear();
    setState('workspaces', [ws('w1', ['session']), ws('w2', ['monitor'])]);
    expect(calls()).toEqual(['monitor.open w2', 'monitor.close w1']);

    m.request.mockClear();
    m.ready.forEach((f) => f());
    expect(calls()).toEqual(['monitor.open w2']);

    m.request.mockClear();
    stop();
    expect(calls()).toEqual(['monitor.close w2']);
  });
});
