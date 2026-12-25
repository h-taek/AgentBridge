// 진단 페이지의 웹 인스펙터 허용. 앱 저장소와 백엔드 명령은 가짜다.
import { afterEach, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';

const h = vi.hoisted(() => ({ saved: null as unknown, inspectable: false }));
vi.mock('../../core/client', () => ({ conn: () => ({ coreVersion: '1.0.0' }), request: vi.fn(async () => null), on: () => () => {}, onReady: () => () => {} }));
vi.mock('../../app_store/api', async () => {
  const { DEFAULT_APP_SETTINGS } = await import('../../app_store/files');
  return { isStoreBlocked: () => false, readAppSettings: async () => h.saved ?? DEFAULT_APP_SETTINGS, writeAppSettings: async (s: unknown) => void (h.saved = s) };
});
vi.mock('../../invoke', () => ({
  call: async (cmd: string, args?: { on: boolean }) => {
    if (cmd === 'diag_set_inspectable') h.inspectable = args!.on;
    return cmd === 'diag_info' ? { version: '1.0.0', commit: 'abc', uptimeSecs: 0 } : undefined;
  },
}));

import { bootDiagnostics } from './diagnostics';
import { Diagnostics } from './pages/Diagnostics';

let dispose: (() => void) | undefined;
afterEach(() => dispose?.());
const flush = async () => {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};

// 잡는 결함: 켠 허용이 저장되지 않거나 앱을 켤 때 다시 걸리지 않아, 오래 켜 둔 뒤 문제가 생겼을 때 인스펙터가 붙지 않는다. 끈 뒤에도
// 다음에 켤 때 허용된 채로 뜬다. 기대값 출처: spec/02 6.8절 '진단'(바로 적용되고 다음에 켤 때도 이어진다).
it('applies the web inspector permission at once and again on the next launch', async () => {
  dispose = render(() => <Diagnostics />, document.body);
  const relaunch = async () => {
    h.inspectable = false;
    bootDiagnostics();
    await flush();
    return h.inspectable;
  };
  const toggle = document.querySelector<HTMLButtonElement>('[data-probe="settings.row.webInspector"] button[role="switch"]')!;

  toggle.click();
  await flush();
  expect(h.inspectable).toBe(true);
  expect(await relaunch()).toBe(true);

  h.inspectable = true;
  toggle.click();
  await flush();
  expect(h.inspectable).toBe(false);
  expect(await relaunch()).toBe(false);
});
