// 검색 창의 느린 두 묶음(대화: core 요청, 파일: 백엔드 요청)을 맡는다. 입력은 디바운스하고, 늦게 온 답은 버리며,
// 한 묶음의 요청이 실패하면 그 묶음만 비운다(spec/02 6.4절, 계획 D4.3).
import type { Row } from './model';

export interface AsyncGroups {
  conversations: Row[];
  files: Row[];
}

export interface SearcherOptions {
  conversations: (text: string) => Promise<Row[]>;
  files: (text: string) => Promise<Row[]>;
  /** 파일 요청이 도는 중에 글을 지웠거나 창을 닫았다 — 백엔드에서 도는 찾기를 멈춘다(요청이 없었으면 부르지 않는다). */
  cancelFiles?: () => void;
  onChange: (groups: AsyncGroups) => void;
  debounceMs: number;
}

export function createSearcher(o: SearcherOptions) {
  let seq = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** 보낸 뒤 아직 답이 안 온 파일 요청 수. */
  let filesPending = 0;
  let groups: AsyncGroups = { conversations: [], files: [] };
  const set = (patch: Partial<AsyncGroups>) => {
    groups = { ...groups, ...patch };
    o.onChange(groups);
  };

  function run(mine: number, text: string): void {
    // 요청이 실패한 묶음은 query()가 비워 둔 그대로 남는다.
    for (const key of ['conversations', 'files'] as const) {
      if (key === 'files') filesPending += 1;
      o[key](text)
        .then(
          (rows) => mine === seq && set({ [key]: rows }),
          () => undefined,
        )
        .finally(() => {
          if (key === 'files') filesPending -= 1;
        });
    }
  }

  const clear = () => {
    if (groups.conversations.length > 0 || groups.files.length > 0) set({ conversations: [], files: [] });
  };

  function query(text: string): void {
    seq += 1;
    clearTimeout(timer);
    // 앞 글의 결과는 새 글의 답이 오기까지(디바운스·요청 중) 보이지 않는다.
    clear();
    if (text === '') {
      if (filesPending > 0) o.cancelFiles?.();
      return;
    }
    const mine = seq;
    timer = setTimeout(() => run(mine, text), o.debounceMs);
  }

  return {
    /** 찾는 글이 바뀌었다. 두 묶음을 비우고 앞서 보낸 요청의 답을 버린다. 빈 글이면 요청도 보내지 않는다. */
    query,
    /** 창이 닫혔다. 대기 중인 요청과 늦게 올 답을 버리고 묶음을 비운다. */
    dispose: () => query(''),
  };
}
