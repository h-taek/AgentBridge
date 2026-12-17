// 창 닫기 확인의 화면 쪽 규약(src-tauri/src/quit.rs와 맞물린다). 백엔드는 가짜다.
import { describe, expect, it, vi } from 'vitest';
import { documentGeneration } from '../documentGeneration';
import { startQuitGuard, type QuitBackend } from './quit';

const flush = async () => {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};

function fake(opts: { generations: number[]; ack?: boolean; guardOk?: (g: number) => boolean }) {
  let request: (id: number) => void = () => {};
  const gens = [...opts.generations];
  const calls: string[] = [];
  const backend: QuitBackend = {
    generation: async () => (gens.length > 1 ? gens.shift()! : gens[0]),
    setGuard: async (_e, g) => {
      calls.push(`guard:${g}`);
      return opts.guardOk ? opts.guardOk(g) : true;
    },
    ack: async (id) => {
      calls.push(`ack:${id}`);
      return opts.ack ?? true;
    },
    cancel: async (id) => void calls.push(`cancel:${id}`),
    proceed: async (id) => void calls.push(`continue:${id}`),
    onRequested: async (fn) => {
      request = fn;
      return () => {};
    },
  };
  return { backend, calls, request: (id: number) => request(id) };
}

const loadedDoc = { readyState: 'complete', defaultView: null } as unknown as Document;

describe('quit guard', () => {
  // 잡는 결함: 문서가 받은 세대가 커밋 처리보다 앞선 낡은 것이면 가드가 곧 지워져 확인 없이 끝난다(load 뒤 다시 읽어 다시 걸어야 한다).
  it('re-arms when the generation changed after load', async () => {
    const f = fake({ generations: [3, 4] });
    startQuitGuard(f.backend, { ask: async () => true }, loadedDoc);
    await flush();
    expect(f.calls).toEqual(['guard:3', 'guard:4']);
  });

  // 잡는 결함: 문서 세대를 커밋 전에 읽은 낡은 값으로 영구히 써서(3) 로드 뒤 확인한 세대(4)로 바뀌지 않으면 이후 웹 페이지 웹뷰·화면 스트림 시작이 모두 거절된다.
  it('hands the generation confirmed after load to the document generation', async () => {
    const f = fake({ generations: [3, 4] });
    startQuitGuard(f.backend, { ask: async () => true }, loadedDoc);
    await flush();
    expect(await documentGeneration()).toBe(4);
  });

  // 잡는 결함: 마감이 지나 백엔드가 버린 요청에 확인 창을 띄워, 눌러도 아무 일도 안 일어나고 가드는 꺼진 채 남는다.
  it('does not ask after a late ack and arms the guard again', async () => {
    const f = fake({ generations: [1], ack: false });
    const ask = vi.fn(async () => true);
    startQuitGuard(f.backend, { ask }, loadedDoc);
    await flush();
    f.calls.length = 0;

    f.request(7);
    await flush();
    expect(ask).not.toHaveBeenCalled();
    expect(f.calls).toEqual(['ack:7', 'guard:1']);
  });

  // 잡는 결함: 확인 창이 떠 있는 동안 ⌘Q를 또 누르면 확인 창이 하나 더 뜬다. 취소해도 앱이 끝난다.
  it('asks once per request and cancels on no', async () => {
    const f = fake({ generations: [1] });
    let answer: (v: boolean) => void = () => {};
    const ask = vi.fn(() => new Promise<boolean>((r) => (answer = r)));
    startQuitGuard(f.backend, { ask }, loadedDoc);
    await flush();
    f.calls.length = 0;

    f.request(2);
    await flush();
    f.request(2);
    await flush();
    expect(ask).toHaveBeenCalledTimes(1);
    answer(false);
    await flush();
    expect(f.calls).toEqual(['ack:2', 'ack:2', 'cancel:2']);
  });
});

describe('before quit', () => {
  // 잡는 결함: core가 PTY를 정리하는(SIGTERM 뒤 최대 3초) 동안 기다리지 않고 끝내 세션 정리가 끊긴다.
  // 반대로 detach가 끝나지 않으면 시한에서 넘어가지 않아 앱이 끝나지 않는다.
  it('waits for the handlers up to ten seconds and then goes on', async () => {
    vi.useFakeTimers();
    try {
      const { beforeQuit, runBeforeQuit } = await import('./quit');
      const off = beforeQuit(() => new Promise<void>(() => {}));
      let done = false;
      void runBeforeQuit().then(() => (done = true));
      await vi.advanceTimersByTimeAsync(9_999);
      expect(done).toBe(false);
      await vi.advanceTimersByTimeAsync(1);
      expect(done).toBe(true);
      off();
    } finally {
      vi.useRealTimers();
    }
  });
});
