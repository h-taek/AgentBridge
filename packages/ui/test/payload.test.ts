import { describe, it } from 'node:test';
import { strict as assert } from 'node:assert';
import { buildPagePrompt, buildViewerPrompt, VIEWER_TEXT_MAX } from '../src/payload/index.ts';

const el = {
  line: 42,
  lineIsAncestor: false,
  selector: '#root > div:nth-of-type(2)',
  tag: 'div class="strip"',
  text: '남은 사용량',
};

describe('viewerPayload.buildViewerPrompt', () => {
  it('요소가 앞, 사용자 글이 뒤에 온다', () => {
    const out = buildViewerPrompt('docs/mockups/a.html', el, '이 여백을 줄여라', { tab: 't1', ref: 'ref_2' });
    assert.ok(out.includes('텍스트: ' + el.text + '\n참조: t1 ref_2\n</agentbridge-element>'));
    const open = out.indexOf('<agentbridge-element>');
    const close = out.indexOf('</agentbridge-element>');
    assert.ok(open === 0);
    assert.ok(close > open);
    assert.ok(out.indexOf('이 여백을 줄여라') > close);
  });

  it('다섯 줄을 채운다', () => {
    const out = buildViewerPrompt('a.html', el, 'x');
    assert.match(out, /^문서: a\.html$/m);
    assert.match(out, /^줄: 42$/m);
    assert.match(out, /^선택자: #root > div:nth-of-type\(2\)$/m);
    assert.match(out, /^태그: div class="strip"$/m);
    assert.match(out, /^텍스트: 남은 사용량$/m);
  });

  it('상위 요소의 줄이면 그렇다고 덧붙인다', () => {
    const out = buildViewerPrompt('a.html', { ...el, lineIsAncestor: true }, 'x');
    assert.match(out, /^줄: 42 \(상위 요소\)$/m);
  });

  it('개행을 접고 <를 이스케이프한다', () => {
    const out = buildViewerPrompt('a.html', { ...el, text: '첫 줄\n둘째 <b>줄</b>' }, 'x');
    assert.match(out, /^텍스트: 첫 줄\\n둘째 &lt;b>줄&lt;\/b>$/m);
  });

  it('텍스트에 길이 상한을 건다', () => {
    const out = buildViewerPrompt('a.html', { ...el, text: 'ㄱ'.repeat(500) }, 'x');
    const line = out.split('\n').find((l) => l.startsWith('텍스트: '))!;
    assert.equal(line.length, '텍스트: '.length + VIEWER_TEXT_MAX + 1); // 잘린 표시 1자
    assert.ok(line.endsWith('…'));
  });

  it('사용자 글이 비어도 요소 덩어리는 온전하다', () => {
    const out = buildViewerPrompt('a.html', el, '');
    assert.ok(out.trimEnd().endsWith('</agentbridge-element>'));
  });
});

describe('buildPagePrompt (일반 웹 페이지 요소 블록)', () => {
  const page = { selector: '#root > div:nth-of-type(2)', tag: 'div class="strip"', text: '남은 사용량' };

  it('문서 자리에 주소를 쓰고 줄은 뺀다', () => {
    const out = buildPagePrompt('https://example.com/a?x=1#top', page, '여백을 줄여라', { tab: 't1', ref: 'ref_2' });
    assert.match(out, /^문서: https:\/\/example\.com\/a\?x=1#top$/m);
    assert.doesNotMatch(out, /^줄:/m);
    assert.match(out, /^선택자: #root > div:nth-of-type\(2\)$/m);
    assert.match(out, /^태그: div class="strip"$/m);
    assert.match(out, /^텍스트: 남은 사용량\n참조: t1 ref_2\n<\/agentbridge-element>$/m);
    assert.ok(out.indexOf('여백을 줄여라') > out.indexOf('</agentbridge-element>'));
  });

  it('주소의 개행·<를 접고 텍스트는 200자에서 자른다', () => {
    const out = buildPagePrompt('https://e.com/<x>\n', { ...page, text: 'a'.repeat(201) }, '');
    assert.match(out, /^문서: https:\/\/e\.com\/&lt;x>\\n$/m);
    assert.match(out, new RegExp(`^텍스트: a{${VIEWER_TEXT_MAX}}…$`, 'm'));
    assert.ok(out.endsWith('</agentbridge-element>'));
  });
});
