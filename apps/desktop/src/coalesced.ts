// 변경 알림마다 다시 읽는 일을 한 줄로 묶는다. 학습 로그처럼 끊임없이 자라는 큰 파일은 한 번 읽는 동안 알림이 여러 번 온다. 알림마다 읽으면
// 읽기가 끝없이 밀리고 그만큼의 내용이 메모리에 쌓인다.

/** 읽는 동안 또 바뀌었으면, 읽는 데 걸린 시간의 이 배수만큼 쉬고 다시 읽는다(읽는 데 쓰는 시간이 5분의 1을 넘지 않게). */
const REST = 4;

/** `run`을 겹치지 않게 부른다. 도는 중에 온 요청은 몇 번이든 쉰 뒤의 한 번으로 묶고, 그 한 번이 끝나는 약속을 돌려준다. */
export function coalesced(run: () => Promise<void>): () => Promise<void> {
  let current: Promise<void> | null = null;
  let next: Promise<void> | null = null;
  let took = 0;
  const launch = (): Promise<void> => {
    const from = performance.now();
    current = run().finally(() => {
      took = performance.now() - from;
      current = null;
    });
    return current;
  };
  return () => {
    if (next) return next;
    if (!current) return launch();
    const after = async () => {
      await new Promise((r) => setTimeout(r, took * REST));
      next = null;
      return launch();
    };
    next = current.then(after, after);
    return next;
  };
}
