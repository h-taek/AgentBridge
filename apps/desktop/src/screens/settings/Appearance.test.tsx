// 모양 페이지의 투명도 막대. 끄는 동안 창 바탕에 바로 비추고, 손을 뗄 때 저장한다.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';

const store = vi.hoisted(() => ({ written: [] as unknown[] }));
vi.mock('../../core/client', () => ({ request: vi.fn(async () => null), on: () => () => {}, onReady: () => () => {} }));
vi.mock('../../app_store/api', () => ({
  isStoreBlocked: () => false,
  // 실제 읽기처럼 마지막으로 쓴 값(없으면 기본값)을 돌려준다.
  readAppSettings: async () => store.written.at(-1) ?? (await import('../../app_store/files')).DEFAULT_APP_SETTINGS,
  writeAppSettings: async (s: unknown) => void store.written.push(s),
}));

import { Appearance } from './pages/Appearance';
import { setApp } from './data';
import { DEFAULT_APP_SETTINGS } from '../../app_store/files';

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  dispose = undefined;
  store.written = [];
});

const glass = () => document.documentElement.style.getPropertyValue('--glass');
const flush = async () => {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};

describe('appearance transparency', () => {
  // 잡는 결함: 막대를 끌어도 창 바탕이 바로 바뀌지 않아 보며 고를 수 없거나, 끄는 내내 파일을 쓰거나, 놓은 값이 저장되지 않는다.
  // 투명 효과를 끄면 막대 값과 상관없이 불투명하고 막대는 닫힌다.
  it('previews the level while dragging, saves it on release, and is opaque and closed while transparency is off', async () => {
    setApp({ ...DEFAULT_APP_SETTINGS, appearance: { snow: true, transparency: true, glassLevel: 15, graphStyle: 'mono' } });
    dispose = render(() => <Appearance />, document.body);
    const range = document.querySelector<HTMLInputElement>('[data-probe="settings.glass"]')!;

    range.value = '100';
    range.dispatchEvent(new Event('input', { bubbles: true }));
    expect(glass()).toBe('rgba(16, 16, 16, 0.6)');
    expect(store.written).toHaveLength(0);

    range.dispatchEvent(new Event('change', { bubbles: true }));
    await flush();
    expect(store.written).toHaveLength(1);
    expect((store.written[0] as typeof DEFAULT_APP_SETTINGS).appearance.glassLevel).toBe(100);

    document.querySelector<HTMLButtonElement>('[data-probe="settings.row.transparency"] button[role="switch"]')!.click();
    await flush();
    expect(glass()).toBe('#101010');
    expect(range.disabled).toBe(true);
  });
});
