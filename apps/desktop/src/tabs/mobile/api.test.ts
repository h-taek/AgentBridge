// 화면 스트림 시작·멈춤의 순서: 멈춤이 아직 끝나지 않은 시작을 앞지르면 탭이 없는데 스트림이 남는다. 백엔드 호출과 Channel은 가짜다.
import { beforeEach, describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({ call: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ Channel: class { onmessage: (data: ArrayBuffer) => void = () => undefined; } }));
vi.mock('../../invoke', () => ({ call: m.call }));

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
    let finishStart!: () => void;
    m.call.mockImplementation((command: string) =>
      command === 'mobile_stream_start' ? new Promise<void>((resolve) => (finishStart = resolve)) : Promise.resolve(),
    );
    const handle = startStream('tab', ref, () => undefined, () => undefined);
    await tick();
    handle.stop();
    await tick();
    expect(commands()).toEqual(['mobile_stream_start']);
    finishStart();
    await tick();
    expect(commands()).toEqual(['mobile_stream_start', 'mobile_stream_stop']);
  });

  // 잡는 결함: 같은 탭의 시작·멈춤에 같은 순번이 안 실려, 백엔드가 늦게 온 옛 시작을 새 스트림과 구별하지 못한다.
  it('numbers every stream per call and stops exactly that number', async () => {
    m.call.mockResolvedValue(undefined);
    const first = startStream('tab', ref, () => undefined, () => undefined);
    await tick();
    first.stop();
    const second = startStream('tab', ref, () => undefined, () => undefined);
    await tick();
    second.stop();
    await tick();
    const calls = m.call.mock.calls.map((c) => [c[0], (c[1] as { seq: number }).seq]);
    const [, seq1] = calls[0];
    const [, seq2] = calls[2];
    expect(seq2).toBeGreaterThan(seq1 as number);
    expect(calls).toEqual([
      ['mobile_stream_start', seq1],
      ['mobile_stream_stop', seq1],
      ['mobile_stream_start', seq2],
      ['mobile_stream_stop', seq2],
    ]);
  });
});
