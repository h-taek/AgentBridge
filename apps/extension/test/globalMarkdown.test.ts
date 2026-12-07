import { strict as assert } from 'assert';
import { slugify, renderDocMarkdown } from '@agentbridge/core';
import { extractTitle, extractSummary } from '@agentbridge/core';

describe('globalMarkdown.render', () => {
  it('slugify: 영문 소문자·하이픈, 한글 보존', () => {
    assert.equal(slugify('Git Flow'), 'git-flow');
    assert.equal(slugify('  배포 절차  '), '배포-절차');   // 한글 보존(gc-tree 원본은 ASCII만)
    assert.equal(slugify('!!!'), 'doc');                    // 빈 결과 fallback
  });
  it('renderDocMarkdown: # 제목 / ## Summary / ## Details 구조 — 검색 키워드 절은 없다', () => {
    const md = renderDocMarkdown({
      title: 'git-flow', summary: 'main은 릴리스 전용', body: 'develop 통합',
    });
    assert.match(md, /^# git-flow\n/);
    assert.match(md, /## Summary\n\nmain은 릴리스 전용/);
    assert.doesNotMatch(md, /## Index Entries/);
    assert.match(md, /## Details\n\ndevelop 통합/);
  });
  it('summary 비면 throw', () => {
    assert.throws(() => renderDocMarkdown({ title: 't', summary: '  ', body: 'b' }), /summary is required/);
  });
});

describe('globalMarkdown.parse', () => {
  const md = renderDocMarkdown({
    title: 'git-flow', summary: 'main은 릴리스 전용', body: 'develop 통합',
  });
  it('extractTitle/Summary 라운드트립', () => {
    assert.equal(extractTitle(md), 'git-flow');
    assert.equal(extractSummary(md), 'main은 릴리스 전용');
  });
  // 옛 기억 파일에는 요약 뒤에 `## Index Entries` 절이 남아 있다 — 요약은 그 앞에서 끊는다.
  it('옛 형식의 검색 키워드 절이 있어도 요약을 그 앞에서 끊는다', () => {
    const old = '# git-flow\n\n## Summary\n\nmain은 릴리스 전용\n\n## Index Entries\n\n- 배포\n\n## Details\n\nx\n';
    assert.equal(extractSummary(old), 'main은 릴리스 전용');
  });
});
