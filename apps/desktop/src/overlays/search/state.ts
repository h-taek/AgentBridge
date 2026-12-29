// 검색 창이 떠 있는가. ⌘K 명령(commands.ts)과 창(Search.tsx)이 함께 읽고 쓴다.
import { createSignal } from 'solid-js';

const [searchOpen, setSearchOpen] = createSignal(false);
export { searchOpen };

/** 창을 열 때 입력 칸에 미리 넣을 글('>'면 명령만 찾고, '$'면 경로로 연다). 창이 뜰 때 한 번 읽는다. */
const [searchSeed, setSearchSeed] = createSignal('');
export { searchSeed };

export const closeSearch = () => setSearchOpen(false);
export const toggleSearch = () => {
  setSearchSeed('');
  setSearchOpen((v) => !v);
};
/** 미리 넣을 글과 함께 연다. 떠 있으면 닫는다(⌘K와 같다). */
export const openSearch = (seed: string) => {
  setSearchSeed(seed);
  setSearchOpen((v) => !v);
};

// 명령 팔레트에서 최근 실행한 명령 id(최근 것이 앞). 앱을 다시 열어도 남도록 웹뷰 저장소에 둔다.
const RECENT_KEY = 'ergane.recentCommands';
const RECENT_KEEP = 10;

export function recentCommands(): string[] {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(RECENT_KEY) ?? '[]');
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [];
  } catch {
    return [];
  }
}

/** 명령 팔레트에서 실행한 명령을 최근 목록 맨 앞에 둔다. */
export function noteRecentCommand(id: string): void {
  const next = [id, ...recentCommands().filter((x) => x !== id)].slice(0, RECENT_KEEP);
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(next));
  } catch {
    // 저장소를 못 쓰면 최근 목록 없이 지낸다.
  }
}
