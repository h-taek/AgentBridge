// md 미리보기 렌더. 문서 안 HTML은 그리되 앱 안에서 실행되거나 앱 생김새를 바꾸는 것은 거른다.
import { describe, expect, it } from 'vitest';
import { renderPreview } from './mdPreview';

describe('md preview rendering', () => {
  // 잡는 결함: README·CHANGELOG 머리의 HTML(<p align="center"><a>…</a></p>)이 글자로 보이거나, 반대로 md 파일에 든 스크립트·
  // 이벤트 속성·javascript: 주소·<style>이 그대로 들어가 앱 웹뷰에서 실행되거나 앱 전체 생김새를 바꾼다.
  it('draws HTML in the document but strips what could run or restyle the app', () => {
    const html = renderPreview(
      [
        '# Title',
        '',
        '<p align="center"><a href="https://example.com/ko">한국어</a></p>',
        '',
        '<script>alert(1)</script>',
        '<img src="x" onerror="alert(1)">',
        '<a href="javascript:alert(1)">bad</a>',
        '<style>body{display:none}</style>',
      ].join('\n'),
    );
    const doc = new DOMParser().parseFromString(html, 'text/html');
    expect(doc.querySelector('h1')!.textContent).toBe('Title');
    const center = doc.querySelector('p[align="center"] a')!;
    expect(center.getAttribute('href')).toBe('https://example.com/ko');
    expect(doc.querySelector('script')).toBeNull();
    expect(doc.querySelector('style')).toBeNull();
    expect(doc.querySelector('img')!.hasAttribute('onerror')).toBe(false);
    expect([...doc.querySelectorAll('a')].some((a) => a.getAttribute('href')?.startsWith('javascript:'))).toBe(false);
  });
});
