// 검색 창을 body에 한 번 붙인다(처음 열 때). 열 때마다 초점이 있는 창으로 옮긴다.
import { createFloat } from '../float';
import { SearchWindow } from './Search';
import { searchOpen } from './state';

let place: (() => void) | null = null;

export function ensureSearchMounted(): void {
  place ??= createFloat(() => <SearchWindow />, 'search-host');
  if (!searchOpen()) place();
}
