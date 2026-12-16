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
  onChange: (groups: AsyncGroups) => void;
  debounceMs: number;
}

export function createSearcher(o: SearcherOptions) {
  let seq = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let groups: AsyncGroups = { conversations: [], files: [] };
  const set = (patch: Partial<AsyncGroups>) => {
    groups = { ...groups, ...patch };
    o.onChange(groups);
  };

  function run(mine: number, text: string): void {
    for (const key of ['conversations', 'files'] as const) {
      o[key](text).then(
        (rows) => mine === seq && set({ [key]: rows }),
        () => mine === seq && set({ [key]: [] }),
      );
    }
  }

  function query(text: string): void {
    seq += 1;
    clearTimeout(timer);
    if (text === '') {
      if (groups.conversations.length > 0 || groups.files.length > 0) set({ conversations: [], files: [] });
      return;
    }
    const mine = seq;
    timer = setTimeout(() => run(mine, text), o.debounceMs);
  }

  return {
    /** 찾는 글이 바뀌었다. 빈 글이면 두 묶음을 비우고 앞서 보낸 요청의 답도 버린다. */
    query,
    /** 창이 닫혔다. 대기 중인 요청과 늦게 올 답을 버리고 묶음을 비운다. */
    dispose: () => query(''),
  };
}
