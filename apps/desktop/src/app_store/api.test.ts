import { beforeEach, describe, expect, it, vi } from 'vitest';
import { DEFAULT_APP_SETTINGS } from './files';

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

  // 잡는 결함: 원본을 옮기지 못한 깨진 파일을 두고도 설정 화면이 쓰기를 열어 다음 저장이 원본을 덮는다. 다시 읽어 파일이 정상이면 풀린다.
  it('blocks writes to a name whose broken file could not be moved, until a later read succeeds', async () => {
    const api = await freshApi();
    let deliver: (e: { payload: unknown }) => void = () => {};
    listen.mockImplementation(async (_name: string, fn: typeof deliver) => {
      deliver = fn;
      return () => {};
    });
    invoke
      .mockImplementationOnce(async () => {
        deliver({ payload: { name: 'app-settings', file: null, error: 'denied' } });
        return null;
      })
      .mockImplementationOnce(async () => ({ version: 1, restoreWindow: false }));

    await api.readStore('app-settings');
    expect(api.isStoreBlocked('app-settings')).toBe(true);
    await api.readStore('app-settings');
    expect(api.isStoreBlocked('app-settings')).toBe(false);
  });

  // 잡는 결함: 앱 설정을 바꿨는데 열린 터미널이 그 사실을 모르고 옛 글꼴 크기로 남는다.
  it('tells subscribers the settings that were saved', async () => {
    const api = await freshApi();
    listen.mockResolvedValue(() => {});
    invoke.mockResolvedValue(undefined);
    const seen: { terminal: { fontSize: number } }[] = [];
    const off = api.onAppSettings((s) => seen.push(s as never));

    await api.writeAppSettings({ ...DEFAULT_APP_SETTINGS, terminal: { ...DEFAULT_APP_SETTINGS.terminal, fontSize: 18 } });

    expect(seen.at(-1)?.terminal.fontSize).toBe(18);
    off();
  });
});
