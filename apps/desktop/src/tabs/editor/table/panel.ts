// 표의 찾기 · 바꾸기. 창은 편집기와 같은 것(FindPanel.tsx)이고, 찾는 일은 find.ts가 한다.
import { FindReplaceState } from 'monaco-editor/editor/contrib/find/browser/findState.js';
import { createPanels, type FindPanels } from '../FindPanel';
import type { Hit } from './find';
import type { Query } from './match';
import type { Source } from './source';

/** 표가 찾기에 내주는 것. */
export interface Place {
  focus(): void;
  /** 고른 셀의 줄(없으면 맨 위 줄). */
  line(): number;
  goTo(line: number): void;
  /** 찾은 셀을 고르고 보인다. */
  show(hit: Hit): void;
  /** 그 결과가 고른 셀이거나 `dir`쪽으로 이미 지난 셀이다. */
  passed(hit: Hit, dir: 1 | -1): boolean;
  /** 결과 하나를 바꾼다. */
  replace(hit: Hit, query: Query, text: string): void;
  replaceAll(query: Query, text: string): void;
  readOnly(): boolean;
  /** 찾는 글이 바뀌었다. 창이 닫히면 null이다. */
  onQuery(query: Query | null): void;
}

export function createTableFind(source: Source, host: HTMLElement, place: Place): FindPanels {
  const state = new FindReplaceState();
  const query = (): Query => ({ search: state.searchString, regexp: state.isRegex, wholeWord: state.wholeWord, caseSensitive: state.matchCase });
  const { find } = source;
  return createPanels(host, {
    state,
    seed() {},
    focus: place.focus,
    line: place.line,
    goTo: place.goTo,
    engine() {
      let changed = () => {};
      const ask = () => {
        const q = query();
        place.onQuery(q.search ? q : null);
        find.setQuery(q);
      };
      ask();
      const off = state.onFindReplaceStateChange(() => {
        const key = JSON.stringify(query());
        if (key !== last) {
          last = key;
          ask();
        }
        changed();
      });
      let last = JSON.stringify(query());
      const step = async (dir: 1 | -1) => {
        const hit = await find.step(dir, place.line(), (h) => place.passed(h, dir));
        if (hit) place.show(hit);
      };
      return {
        read: () => {
          const { total, at } = find.count();
          const q = query();
          return { ...q, replace: state.replaceString, total, more: false, at, readOnly: place.readOnly() };
        },
        listen: (fn) => {
          changed = fn;
          find.onChange = fn;
        },
        next: () => step(1),
        previous: () => step(-1),
        replace() {
          const hit = find.now();
          // 편집기처럼, 결과를 고르고 있을 때만 바꾸고 다음으로 간다.
          if (hit && !place.readOnly()) place.replace(hit, query(), state.replaceString);
          void step(1);
        },
        replaceAll: () => !place.readOnly() && place.replaceAll(query(), state.replaceString),
        dispose() {
          off.dispose();
          find.onChange = null;
          place.onQuery(null);
          find.setQuery(null);
        },
      };
    },
  });
}
