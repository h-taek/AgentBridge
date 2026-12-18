// 검색 창이 떠 있는가. ⌘K 명령(commands.ts)과 창(Search.tsx)이 함께 읽고 쓴다.
import { createSignal } from 'solid-js';

const [searchOpen, setSearchOpen] = createSignal(false);
export { searchOpen };

/** 창을 열 때 입력 칸에 미리 넣을 글('>'면 명령만 찾는다). 창이 뜰 때 한 번 읽는다. */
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
