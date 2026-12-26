// 사용량 페이지: 회복까지 남은 시간이 시간이 흐르면 다시 계산돼야 한다.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';

vi.mock('../../../core/client', () => ({
  request: vi.fn(async () => null),
  on: () => () => {},
  onReady: () => () => {},
}));
vi.mock('../../../app_store/api', () => ({
  isStoreBlocked: () => false,
  readAppSettings: async () => ({}),
  writeAppSettings: async () => {},
}));

import { setUsage } from '../data';
import { Usage } from './Usage';

let dispose: (() => void) | undefined;
beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-12-17T00:00:00Z'));
});
afterEach(() => {
  dispose?.();
  dispose = undefined;
  vi.useRealTimers();
});

describe('usage page', () => {
  // 잡는 결함: 화면을 연 시각에 굳은 남은 시간을 계속 보여, 회복 시각이 지나도 '5분 뒤 회복'이 남는다.
  it('counts the time until the reset down every minute', () => {
    setUsage([
      {
        cli: 'claude',
        planName: 'Max',
        status: 'ok',
        windows: [{ id: 'session', usedPercent: 19, resetsAt: Date.now() + 5 * 60_000 }],
        fetchedAt: Date.now(),
      } as never,
    ]);
    dispose = render(() => <Usage />, document.body);
    expect(document.body.textContent).toContain('Resets in 5m');

    vi.advanceTimersByTime(60_000);

    expect(document.body.textContent).toContain('Resets in 4m');
  });
});
