// 모니터 탭 몸체: core 읽기·다시 읽기·옛 응답 버리기·빈 상태. core 연결과 store는 가짜다.
import { render } from 'solid-js/web';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({
  request: vi.fn(),
  handlers: new Map<string, (p: { workspaceId: string }) => void>(),
  readyHandlers: [] as Array<() => void>,
  state: { workspaces: [] as { path: string; workspaceId: string | null }[], focusPath: null as string | null },
}));

vi.mock('../../core/client', () => ({
  request: m.request,
  on: (method: string, fn: (p: { workspaceId: string }) => void) => {
    m.handlers.set(method, fn);
    return () => m.handlers.delete(method);
  },
  onReady: (fn: () => void) => {
    m.readyHandlers.push(fn);
    return () => undefined;
  },
}));
vi.mock('../../state/store', () => ({
  state: m.state,
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

const { MonitorBody } = await import('./Body');

// jsdom은 배치를 하지 않아 폭이 늘 0이다. 판은 폭을 잰 뒤에 카드를 그리므로 판 폭을 준다.
Object.defineProperty(HTMLElement.prototype, 'clientWidth', { configurable: true, get: () => 600 });

const WS = '/ws';
const tab = { id: 'monitor:/ws', kind: 'monitor', title: '모니터', data: { path: WS } };
const text = (key: string, title: string) => ({ key, title, kind: 'text' as const, text: 'body', updatedAt: new Date().toISOString() });
const flush = async () => {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};
const titles = (host: HTMLElement) => [...host.querySelectorAll('[data-probe="monitor.card"] .mt .ttl')].map((el) => el.textContent);

let host: HTMLDivElement;
let dispose: () => void;

function mount() {
  host = document.createElement('div');
  document.body.append(host);
  dispose = render(() => <MonitorBody tab={tab as never} visible focused />, host);
}

beforeEach(() => {
  m.request.mockReset();
  m.handlers.clear();
  m.readyHandlers.length = 0;
  m.state.workspaces = [{ path: WS, workspaceId: 'w1' }];
});
afterEach(() => {
  dispose?.();
  host?.remove();
});

describe('MonitorBody', () => {
  // 잡는 결함: 카드가 목록의 순서가 아니라 다른 순서로 그려진다(spec 6.9 •5).
  // 잡는 결함: 다른 워크스페이스의 변경에도 다시 읽어 불필요한 요청과 깜빡임이 생긴다.
  it('draws cards in list order and rereads only for its own workspace', async () => {
    m.request.mockResolvedValueOnce({ items: [text('b', 'Second'), text('a', 'First')] });
    mount();
    await flush();
    expect(titles(host)).toEqual(['Second', 'First']);

    m.request.mockResolvedValueOnce({ items: [text('a', 'First'), text('c', 'Third')] });
    m.handlers.get('monitor.changed')!({ workspaceId: 'other' });
    await flush();
    expect(m.request).toHaveBeenCalledTimes(1);

    m.handlers.get('monitor.changed')!({ workspaceId: 'w1' });
    await flush();
    expect(m.request).toHaveBeenLastCalledWith('monitor.list', { workspaceId: 'w1' });
    expect(titles(host)).toEqual(['First', 'Third']);
  });

  // 잡는 결함: 다시 읽을 때마다 카드를 지우고 새로 만들어 값이 이어서 움직이지 못하고 깜빡인다(같은 키의 카드는 그대로 두고
  // 값만 바꾼다).
  it('keeps the same card element for the same key across rereads', async () => {
    m.request.mockResolvedValueOnce({ items: [text('a', 'First')] });
    mount();
    await flush();
    const before = host.querySelector('[data-probe="monitor.card"]');
    m.request.mockResolvedValueOnce({ items: [text('a', 'Renamed')] });
    m.handlers.get('monitor.changed')!({ workspaceId: 'w1' });
    await flush();
    expect(titles(host)).toEqual(['Renamed']);
    expect(host.querySelector('[data-probe="monitor.card"]')).toBe(before);
  });

  // 잡는 결함: 먼저 보낸 요청의 늦은 응답이 나중 요청의 결과를 덮어써 옛 항목이 남는다.
  it('drops a stale response that arrives after a newer request', async () => {
    let resolveOld!: (v: unknown) => void;
    let resolveNew!: (v: unknown) => void;
    m.request
      .mockImplementationOnce(() => new Promise((r) => (resolveOld = r)))
      .mockImplementationOnce(() => new Promise((r) => (resolveNew = r)));
    mount();
    m.handlers.get('monitor.changed')!({ workspaceId: 'w1' });
    resolveNew({ items: [text('n', 'New')] });
    await flush();
    resolveOld({ items: [text('o', 'Old')] });
    await flush();
    expect(titles(host)).toEqual(['New']);
  });

  // 잡는 결함: 연결되지 않은 워크스페이스에서 id 없이 core를 불러 오류가 나거나 빈 목록을 항목 없음으로 잘못 낸다.
  it('asks nothing when the workspace has no id and shows the empty state', async () => {
    m.state.workspaces = [{ path: WS, workspaceId: null }];
    mount();
    await flush();
    expect(m.request).not.toHaveBeenCalled();
    expect(host.querySelector('[data-probe="monitor.empty"]')).not.toBeNull();
  });

  // 잡는 결함: 빈 목록이 빈 카드 틀로 남고 빈 상태가 나오지 않는다.
  it('shows the empty state for an empty list', async () => {
    m.request.mockResolvedValueOnce({ items: [] });
    mount();
    await flush();
    expect(host.querySelector('[data-probe="monitor.empty"]')).not.toBeNull();
    expect(host.querySelector('[data-probe="monitor.card"]')).toBeNull();
  });

  // 잡는 결함: 읽기 실패가 조용히 빈 화면이 되어 원인을 알 수 없다.
  it('shows the error when the list cannot be read', async () => {
    m.request.mockRejectedValueOnce(new Error('timeout'));
    mount();
    await flush();
    expect(host.querySelector('[data-probe="monitor.error"]')?.textContent).toContain('timeout');
  });

  // 잡는 결함: 상대 시각('N분 전')이 읽을 때 한 번만 정해져, 다시 읽지 않는 동안 '방금'이 몇 시간이고 그대로 남는다.
  it('refreshes the relative time on its own while nothing is reread', async () => {
    vi.useFakeTimers();
    try {
      m.request.mockResolvedValue({ items: [text('a', 'A')] });
      mount();
      await vi.advanceTimersByTimeAsync(0);
      const stamp = () => host.querySelector('[data-probe="monitor.card.updated"]')!.textContent;
      expect(stamp()).toBe('just now');
      await vi.advanceTimersByTimeAsync(5 * 60_000);
      expect(stamp()).toBe('5 min ago');
      expect(m.request).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });
});
