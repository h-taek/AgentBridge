// 검색 창을 body에 한 번 붙인다. 공통 틀의 OverlayHost는 D2 파일이라 건드리지 않고, 처음 열 때 스스로 붙는다.
import { render } from 'solid-js/web';
import { SearchWindow } from './Search';

let host: HTMLElement | null = null;

export function ensureSearchMounted(): void {
  if (host) return;
  host = document.createElement('div');
  host.className = 'search-host';
  document.body.appendChild(host);
  render(() => <SearchWindow />, host);
}
