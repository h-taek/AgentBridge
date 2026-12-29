// 문서 세대: 커밋 전에 읽은 낡은 값이 영구히 남아 이후 웹 페이지 웹뷰·화면 스트림 시작이 모두 거절되지 않게 한다.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { AppError } from './invoke';

const m = vi.hoisted(() => ({ call: vi.fn() }));
vi.mock('./invoke', async (orig) => ({ ...(await orig<typeof import('./invoke')>()), call: m.call }));

let mod: typeof import('./documentGeneration');
beforeEach(async () => {
  m.call.mockReset();
  vi.resetModules();
  mod = await import('./documentGeneration');
});

const stale = () => new AppError('conflict', '앞 문서의 요청이다', { staleDocument: true });

describe('documentGeneration', () => {
  // 잡는 결함: 읽기 실패(-1 등)를 담아 둬 이후 모든 요청이 낡은 세대로 거절된다. 성공한 값은 다시 읽지 않는다.
  it('does not keep a failed read but keeps a successful one', async () => {
    m.call.mockRejectedValueOnce(new AppError('unavailable', 'x')).mockResolvedValue(3);
    await expect(mod.documentGeneration()).rejects.toThrow();
    expect(await mod.documentGeneration()).toBe(3);
    expect(await mod.documentGeneration()).toBe(3);
    expect(m.call).toHaveBeenCalledTimes(2);
  });

  // 잡는 결함: 로드 커밋 전에 읽은 앞 문서의 세대(2)가 남아 이후 웹뷰·스트림 시작이 전부 거절된다. 로드 뒤 확인한 세대로 바뀌어야 한다.
  it('uses the generation confirmed after load instead of the early one', async () => {
    m.call.mockResolvedValue(2);
    expect(await mod.documentGeneration()).toBe(2);
    mod.rememberGeneration(3);
    expect(await mod.documentGeneration()).toBe(3);
  });

  // 잡는 결함: 세대가 낡았다는 거절을 받고도 그대로 실패한다. 다시 읽어 한 번만 되풀이하고, 다른 오류나 두 번째 거절은 되풀이하지 않는다.
  it('re-reads the generation once after a stale-document refusal', async () => {
    m.call.mockResolvedValueOnce(2).mockResolvedValueOnce(3);
    const run = vi.fn(async (g: number) => {
      if (g === 2) throw stale();
      return `ok${g}`;
    });
    expect(await mod.withGeneration(run)).toBe('ok3');
    expect(run.mock.calls.map((c) => c[0])).toEqual([2, 3]);

    m.call.mockReset().mockResolvedValue(5);
    const other = vi.fn(async () => {
      throw new AppError('conflict', '이미 열린 탭이다');
    });
    await expect(mod.withGeneration(other)).rejects.toThrow('이미 열린 탭이다');
    expect(other).toHaveBeenCalledTimes(1);

    const always = vi.fn(async () => {
      throw stale();
    });
    await expect(mod.withGeneration(always)).rejects.toThrow('앞 문서의 요청이다');
    expect(always).toHaveBeenCalledTimes(2);
  });
});
