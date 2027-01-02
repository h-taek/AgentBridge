// 일반 페이지: 앱 설정 파일을 옮기지 못해 막혔으면 앱 설정 줄을 모두 닫는다.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';

const blocked = vi.hoisted(() => ({ on: false }));
vi.mock('../../core/client', () => ({
  conn: () => ({ state: 'connecting', epoch: 0 }),
  request: vi.fn(async () => null),
  on: () => () => {},
  onReady: () => () => {},
}));
vi.mock('../../app_store/api', () => ({
  isStoreBlocked: () => blocked.on,
  readAppSettings: async () => ({}),
  writeAppSettings: async () => {},
}));

import { General } from './pages/General';

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  dispose = undefined;
  blocked.on = false;
});

describe('general page lock', () => {
  // 잡는 결함: 원본을 옮기지 못한 앱 설정 파일이 있는데 설정을 바꾸는 줄이 열려 있어, 저장이 실패하거나 원본을 덮는 쪽으로 간다.
  it('closes the app setting rows while the app settings file is blocked', () => {
    blocked.on = true;
    dispose = render(() => <General />, document.body);

    const toggles = [...document.querySelectorAll<HTMLButtonElement>('button[role="switch"]')];
    expect(toggles.length).toBeGreaterThan(0);
    for (const b of toggles) expect(b.disabled, b.outerHTML).toBe(true);
    expect(document.querySelector('[data-probe="settings.appStore.blocked"]')).not.toBeNull();
  });
});
