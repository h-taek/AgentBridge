// 검색 창이 떠 있는가. ⌘K 명령(commands.ts)과 창(Search.tsx)이 함께 읽고 쓴다.
import { createSignal } from 'solid-js';

const [searchOpen, setSearchOpen] = createSignal(false);
export { searchOpen };

export const closeSearch = () => setSearchOpen(false);
export const toggleSearch = () => setSearchOpen((v) => !v);
