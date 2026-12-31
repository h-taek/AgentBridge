// 모바일 탭 몸체: 켜진 기기가 없을 때의 안내, 켜진 첫 기기 자동 연결, 머리 줄 단추, 꺼진 기기 고르면 켜기. 백엔드·store·메뉴는 가짜다.
import { render } from 'solid-js/web';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { t } from '../../i18n';
import type { DeviceList } from './model';

const m = vi.hoisted(() => ({
  devices: vi.fn(),
  boot: vi.fn(),
  home: vi.fn(),
  startStream: vi.fn(),
  stop: vi.fn(),
  setTabData: vi.fn(),
  openMenu: vi.fn(),
  toast: vi.fn(),
}));

vi.mock('./api', () => ({
  devices: m.devices,
  boot: m.boot,
  home: m.home,
  restart: vi.fn(),
  power: vi.fn(),
  startStream: m.startStream,
}));
vi.mock('./render', () => ({
  FrameRenderer: class {
    jpeg() {}
    h264Config() {}
    h264Frame() {}
    dispose() {}
  },
  hasWebCodecs: () => true,
}));
vi.mock('../../state/store', () => ({
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
  setTabData: m.setTabData,
  state: { workspaces: [], windows: [] },
}));
vi.mock('../../overlays', () => ({ openMenu: m.openMenu, toast: m.toast }));

const { MobileBody } = await import('./Body');
const { AppError } = await import('../../invoke');

const empty = { available: true, reason: null, devices: [] };
const flush = async () => {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};
const probe = (host: HTMLElement, name: string) => host.querySelector<HTMLElement>(`[data-probe="${name}"]`);

let host: HTMLDivElement;
let dispose: () => void;
const mount = (data: { path: string; device?: { platform: 'ios' | 'android'; id: string; name?: string } }) => {
  const tab = { id: 'mobile:/ws', kind: 'mobile', title: '모바일', data };
  dispose = render(() => <MobileBody tab={tab} visible={true} focused={true} />, host);
};

beforeEach(() => {
  host = document.createElement('div');
  document.body.append(host);
  for (const fn of Object.values(m)) fn.mockReset();
  m.startStream.mockReturnValue({ stop: m.stop });
  m.boot.mockResolvedValue(undefined);
  m.home.mockResolvedValue(undefined);
});
afterEach(() => {
  dispose?.();
  host.remove();
});

const withDevices = (ios: DeviceList['ios']['devices']): DeviceList => ({ ios: { ...empty, devices: ios }, android: { ...empty } });

describe('MobileBody', () => {
  // 잡는 결함: 켜진 기기가 없는데 화면을 요청하거나, 안내 없이 빈 칸이 된다. 단추는 눌러도 갈 데가 없으니 막혀 있어야 한다.
  it('shows the no-device guidance and keeps the buttons off when nothing is booted', async () => {
    m.devices.mockResolvedValue(withDevices([{ id: 'U1', name: 'iPhone 17', state: 'shutdown' }]));
    mount({ path: '/ws' });
    await flush();
    expect(probe(host, 'mobile.state')?.textContent).toContain(t('mobile.state.none'));
    expect(probe(host, 'mobile.device')?.textContent).toContain(t('mobile.noDevice'));
    expect(m.startStream).not.toHaveBeenCalled();
    for (const name of ['mobile.restart', 'mobile.home', 'mobile.power']) expect(probe(host, name)).toHaveProperty('disabled', true);
  });

  // 잡는 결함: 켜진 기기가 있어도 탭이 기기를 안 붙이거나, 붙인 기기를 탭 상태에 저장하지 않아 다시 열면 다른 기기가 된다.
  it('attaches the first booted device, saves it in the tab, and starts its stream', async () => {
    m.devices.mockResolvedValue(withDevices([{ id: 'U1', name: 'iPhone 18 Pro', state: 'booted' }]));
    mount({ path: '/ws' });
    await flush();
    expect(m.setTabData).toHaveBeenCalledWith('mobile:/ws', { path: '/ws', device: { platform: 'ios', id: 'U1', name: 'iPhone 18 Pro', physical: false } });
  });

  // 잡는 결함: 고른 기기가 켜져 있는데 스트림이 안 열리고, 홈 단추가 그 기기가 아닌 곳으로 가거나 실패를 삼킨다.
  it('streams the chosen booted device; the Home button targets it and reports a failure', async () => {
    m.devices.mockResolvedValue(withDevices([{ id: 'U1', name: 'iPhone 18 Pro', state: 'booted' }]));
    m.home.mockRejectedValue(new Error('boom'));
    mount({ path: '/ws', device: { platform: 'ios', id: 'U1', name: 'iPhone 18 Pro' } });
    await flush();
    expect(m.startStream).toHaveBeenCalledTimes(1);
    expect(m.startStream.mock.calls[0][2]).toEqual({ platform: 'ios', id: 'U1', name: 'iPhone 18 Pro', physical: false });
    probe(host, 'mobile.home')!.click();
    await flush();
    expect(m.home).toHaveBeenCalledWith('', { platform: 'ios', id: 'U1', name: 'iPhone 18 Pro', physical: false });
    expect(m.toast).toHaveBeenCalledWith(expect.objectContaining({ kind: 'error' }));
  });

  // 잡는 결함: 메뉴에서 꺼진 기기를 골랐는데 켜지지 않거나, 고른 기기를 탭에 저장하지 않는다.
  it('boots a powered-off device picked from the device menu', async () => {
    m.devices.mockResolvedValue(withDevices([{ id: 'U2', name: 'iPad', state: 'shutdown' }]));
    m.openMenu.mockResolvedValue('ios|U2');
    mount({ path: '/ws' });
    await flush();
    probe(host, 'mobile.device')!.click();
    await flush();
    expect(m.openMenu.mock.calls[0][2]).toMatchObject({ probe: 'mobile-device' });
    expect(m.boot).toHaveBeenCalledWith('', { platform: 'ios', id: 'U2', name: 'iPad', physical: false });
    expect(m.setTabData).toHaveBeenCalledWith('mobile:/ws', { path: '/ws', device: { platform: 'ios', id: 'U2', name: 'iPad', physical: false } });
  });

  // 잡는 결함: 첫 화면을 받기 전의 실패(서버 시작 실패·끊김)에서 영영 다시 붙지 않는다. 다시 붙기는 2초 · 4초로 늘어나고, 설치 필요 같은 영구
  // 오류는 되풀이하지 않는다.
  describe('reconnecting', () => {
    const status = (state: string, kind?: string) => {
      const body = new TextEncoder().encode(JSON.stringify({ state, kind, message: 'boom' }));
      return new Uint8Array([1, ...body]).buffer;
    };

    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it('retries a transient failure with growing delays and gives up on a permanent one', async () => {
      m.devices.mockResolvedValue(withDevices([{ id: 'U1', name: 'iPhone 18 Pro', state: 'booted' }]));
      mount({ path: '/ws', device: { platform: 'ios', id: 'U1', name: 'iPhone 18 Pro' } });
      await vi.advanceTimersByTimeAsync(0);
      expect(m.startStream).toHaveBeenCalledTimes(1);

      m.startStream.mock.calls[0][3](status('error', 'io'));
      await vi.advanceTimersByTimeAsync(1999);
      expect(m.startStream).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(1);
      expect(m.startStream).toHaveBeenCalledTimes(2);

      // 시작 명령 자체가 실패해도 다시 붙는다(두 번째는 4초 뒤).
      m.startStream.mock.calls[1][4](new AppError('io', 'start failed'));
      await vi.advanceTimersByTimeAsync(3999);
      expect(m.startStream).toHaveBeenCalledTimes(2);
      await vi.advanceTimersByTimeAsync(1);
      expect(m.startStream).toHaveBeenCalledTimes(3);

      m.startStream.mock.calls[2][3](status('error', 'tool-missing'));
      await vi.advanceTimersByTimeAsync(120_000);
      expect(m.startStream).toHaveBeenCalledTimes(3);
    });

    // 잡는 결함: 오류가 올 때마다 다시 붙기 타이머를 새로 걸어, 오류가 계속 오는 동안은 재연결이 영영 일어나지 않는다.
    it('arms the reconnect timer on the first failure and does not push it back when more errors arrive', async () => {
      m.devices.mockResolvedValue(withDevices([{ id: 'U1', name: 'iPhone 18 Pro', state: 'booted' }]));
      mount({ path: '/ws', device: { platform: 'ios', id: 'U1', name: 'iPhone 18 Pro' } });
      await vi.advanceTimersByTimeAsync(0);
      const onMessage = m.startStream.mock.calls[0][3];
      onMessage(status('error', 'io'));
      await vi.advanceTimersByTimeAsync(900);
      onMessage(status('error', 'io'));
      await vi.advanceTimersByTimeAsync(900);
      onMessage(status('error', 'io'));
      expect(m.startStream).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(200);
      expect(m.startStream).toHaveBeenCalledTimes(2);
    });
  });
});
