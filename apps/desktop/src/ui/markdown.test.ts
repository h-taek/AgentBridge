import { describe, expect, it } from 'vitest';
import { renderMarkdown } from './markdown';

describe('renderMarkdown', () => {
  // 잡는 결함: 기억·요약 문서 안의 HTML이 그대로 DOM에 들어가 스크립트·이벤트 처리기가 앱 권한으로 돈다(spec/02 6.5절 렌더러, html: false).
  it('escapes raw HTML in the document', () => {
    const html = renderMarkdown('# t\n\n<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>');
    expect(html).not.toMatch(/<script|<img/);
    expect(html).toContain('&lt;script&gt;');
  });
});
