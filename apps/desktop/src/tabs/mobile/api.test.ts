// 화면 스트림 시작·멈춤의 순서: 멈춤이 아직 끝나지 않은 시작을 앞지르면 탭이 없는데 스트림이 남는다. 백엔드 호출과 Channel은 가짜다.
import { beforeEach, describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({ call: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ Channel: class { onmessage: (data: ArrayBuffer) => void = () => undefined; } }));
vi.mock('../../invoke', () => ({ call: m.call }));
vi.mock('../../documentGeneration', () => ({ withGeneration: <T,>(run: (g: number) => Promise<T>) => run(7) }));

const { startStream } = await import('./api');

const ref = { platform: 'ios' as const, id: 'U1', name: 'iPhone' };
const tick = async () => {
  for (let i = 0; i < 5; i++) await Promise.resolve();
};
const commands = () => m.call.mock.calls.map((c) => c[0] as string);

beforeEach(() => m.call.mockReset());

describe('startStream', () => {
  // 잡는 결함: 시작 명령이 아직 끝나지 않았는데 멈춤을 먼저 보내 백엔드에서 멈춤 → 시작 순서가 되고, 닫힌 탭의 스트림이 남는다.
  it('sends the stop only after the start in flight has finished', async () => {
    let finishStart!: (id: number) => void;
    m.call.mockImplementation((command: string) =>
      command === 'mobile_stream_start' ? new Promise<number>((resolve) => (finishStart = resolve)) : Promise.resolve(),
    );
    const handle = startStream('', 'tab', ref, () => undefined, () => undefined);
    await tick();
    handle.stop();
    await tick();
    expect(commands()).toEqual(['mobile_stream_start']);
    finishStart(1);
    await tick();
    expect(commands()).toEqual(['mobile_stream_start', 'mobile_stream_stop']);
  });

  // 잡는 결함: 멈춤이 백엔드가 발급한 스트림 번호가 아닌 웹뷰 쪽 번호로 가서, 웹뷰를 다시 불러온 뒤 번호가 겹쳐 엉뚱한 스트림을 멈추거나 못 멈춘다.
  it('stops each stream by the number the backend issued for its start', async () => {
    let issued = 100;
    m.call.mockImplementation((command: string) => Promise.resolve(command === 'mobile_stream_start' ? ++issued : undefined));
    const first = startStream('', 'tab', ref, () => undefined, () => undefined);
    await tick();
    first.stop();
    const second = startStream('', 'tab', ref, () => undefined, () => undefined);
    await tick();
    second.stop();
    await tick();
    // 시작은 이 문서의 세대를 싣는다(앞 문서의 늦은 시작을 백엔드가 거절하게).
    expect(m.call.mock.calls[0][1]).toMatchObject({ generation: 7, tabId: 'tab' });
    expect(m.call.mock.calls.map((c) => [c[0], (c[1] as { id?: number }).id])).toEqual([
      ['mobile_stream_start', undefined],
      ['mobile_stream_stop', 101],
      ['mobile_stream_start', undefined],
      ['mobile_stream_stop', 102],
    ]);
  });

  // 잡는 결함: 시작이 실패해 번호를 못 받았는데 멈춤을 보내 백엔드가 엉뚱한 번호를 받는다.
  it('sends no stop for a start that failed', async () => {
    m.call.mockImplementation((command: string) => (command === 'mobile_stream_start' ? Promise.reject(new Error('x')) : Promise.resolve()));
    const onFail = vi.fn();
    const handle = startStream('', 'tab', ref, () => undefined, onFail);
    await tick();
    handle.stop();
    await tick();
    expect(onFail).toHaveBeenCalledTimes(1);
    expect(commands()).toEqual(['mobile_stream_start']);
  });
});
