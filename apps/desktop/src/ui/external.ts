// 문서 안 링크를 시스템 브라우저로 연다(VS Code가 마크다운 링크를 여는 방식). 메인 웹뷰는 앱 문서 밖으로 이동하지 못하므로 링크 이동은 늘 막고
// 이 함수로 연다. 웹 주소와 메일 주소만 열고, 그 밖의 링크(문서 안 앵커·상대 경로 등)는 아무 일도 하지 않는다.
import { call } from '../invoke';

const OPENABLE = /^(https?:|mailto:)/i;

export function isExternalLink(href: string | null | undefined): href is string {
  return !!href && OPENABLE.test(href);
}

/** 문서 안에서 링크를 눌렀을 때의 처리기. 링크를 누르면 늘 기본 이동을 막는다. */
export function openLinkInSystemBrowser(e: MouseEvent): void {
  const a = (e.target as Element | null)?.closest?.('a[href]');
  if (!a) return;
  e.preventDefault();
  const href = a.getAttribute('href');
  if (isExternalLink(href)) void call<void>('browser_open_external', { url: href }).catch(() => undefined);
}
