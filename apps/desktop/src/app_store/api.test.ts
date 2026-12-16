import { beforeEach, describe, expect, it, vi } from 'vitest';

const listen = vi.fn();
const invoke = vi.fn();
vi.mock('@tauri-apps/api/event', () => ({ listen: (...args: unknown[]) => listen(...args) }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

async function freshApi() {
  vi.resetModules();
  return import('./api');
}

beforeEach(() => {
  listen.mockReset();
  invoke.mockReset();
});

describe('readStore', () => {
  // 잡는 결함: 이벤트 구독(listen)이 실패하면 저장소 읽기까지 실패해 앱이 설정 없이 뜨거나 멈추고, 다시 구독하지도 않는다.
  it('still reads when the broken-file subscription fails and subscribes again next time', async () => {
    const api = await freshApi();
    listen.mockRejectedValueOnce(new Error('no permission')).mockResolvedValue(() => {});
    invoke.mockResolvedValue({ version: 1, restoreWindow: false });

    expect(await api.readStore('app-settings')).toEqual({ restoreWindow: false });
    expect(listen).toHaveBeenCalledTimes(1);
    expect(await api.readStore('app-settings')).toEqual({ restoreWindow: false });
    expect(listen).toHaveBeenCalledTimes(2);
    await api.readStore('app-settings');
    expect(listen).toHaveBeenCalledTimes(2);
  });

  // 잡는 결함: 구독하기 전에 일어난 '깨진 파일' 알림을 나중에 구독한 화면이 못 받는다.
  it('replays broken-file notices to a late subscriber', async () => {
    const api = await freshApi();
    let deliver: (e: { payload: unknown }) => void = () => {};
    listen.mockImplementation(async (_name: string, fn: typeof deliver) => {
      deliver = fn;
      return () => {};
    });
    invoke.mockImplementation(async () => {
      deliver({ payload: { name: 'app-settings', file: 'app-settings.broken-1.json' } });
      return null;
    });

    expect(await api.readStore('app-settings')).toBeNull();
    const seen: unknown[] = [];
    api.onStoreBroken((b) => seen.push(b));

    expect(seen).toEqual([{ name: 'app-settings', file: 'app-settings.broken-1.json' }]);
  });
});
