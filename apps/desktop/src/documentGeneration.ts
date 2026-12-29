// 이 문서(메인 웹뷰에 지금 떠 있는 페이지)의 세대. 백엔드는 메인 웹뷰에 새 문서가 들어설 때마다 세대를 올리고(`quit_generation`), 웹 페이지 웹뷰·
// 화면 스트림을 만드는 요청이 싣고 온 세대가 지금 것이 아니면 거절한다. 다시 로드되기 전 문서가 늦게 보낸 요청이 새 화면 위에 자원을 남기지 않게 한다.
//
// 세대를 로드 커밋 전에 읽으면 앞 문서의 값이라 이후 요청이 모두 거절된다. 그래서 (1) 종료 확인(shell/quit.ts)이 로드 뒤 다시 확인한 세대를 알려 주고
// (`rememberGeneration`), (2) 읽기 실패는 담아 두지 않으며, (3) 세대가 낡았다는 거절을 받으면 다시 읽고 한 번 되풀이한다(`withGeneration`).
import { AppError, call } from './invoke';

let cached: Promise<number> | null = null;

/** 이 문서의 세대. 읽기에 성공한 값만 담아 둔다(실패는 다음 호출이 다시 읽는다). */
export function documentGeneration(): Promise<number> {
  if (!cached) {
    const read = call<number>('quit_generation');
    cached = read;
    read.catch(() => {
      if (cached === read) cached = null;
    });
  }
  return cached;
}

/** 로드 뒤 다시 확인한 세대로 바꾼다. */
export function rememberGeneration(generation: number): void {
  cached = Promise.resolve(generation);
}

/** 백엔드가 낡은 문서의 요청이라며 거절했는가(`ensure_current_document`). */
export function isStaleDocument(e: unknown): boolean {
  return e instanceof AppError && e.kind === 'conflict' && (e.data as { staleDocument?: boolean } | undefined)?.staleDocument === true;
}

/** `run`에 이 문서의 세대를 주고 부른다. 세대가 낡았다고 거절당하면 다시 읽어 한 번 더 부른다. */
export async function withGeneration<T>(run: (generation: number) => Promise<T>): Promise<T> {
  try {
    return await run(await documentGeneration());
  } catch (e) {
    if (!isStaleDocument(e)) throw e;
    cached = null;
    return run(await documentGeneration());
  }
}
