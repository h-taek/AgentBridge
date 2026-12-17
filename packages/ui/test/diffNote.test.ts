import { describe, it } from 'node:test';
import { strict as assert } from 'node:assert';
import { buildDiffNotePrompt, DIFF_CODE_MAX } from '../src/payload/index.ts';

const base = { file: 'src/a.ts', startLine: 3, endLine: 5, side: 'new' as const, code: 'let x = 1;', note: '이름을 바꿔 줘' };

describe('diffNote.buildDiffNotePrompt', () => {
  it('블록이 앞, 메모가 뒤에 온다', () => {
    const out = buildDiffNotePrompt(base);
    assert.ok(out.startsWith('<agentbridge-diff-note>\n'));
    const close = out.indexOf('</agentbridge-diff-note>');
    assert.ok(close > 0);
    assert.equal(out.slice(close + '</agentbridge-diff-note>'.length), '\n이름을 바꿔 줘');
  });

  it('파일, 줄, 코드 세 줄을 채운다', () => {
    const out = buildDiffNotePrompt(base);
    assert.match(out, /^파일: src\/a\.ts$/m);
    assert.match(out, /^줄: 3-5 \(새 파일 쪽\)$/m);
    assert.match(out, /^코드: let x = 1;$/m);
  });

  it('옛 파일 쪽은 옛 파일 쪽이라고 적는다', () => {
    const out = buildDiffNotePrompt({ ...base, side: 'old', startLine: 8, endLine: 8 });
    assert.match(out, /^줄: 8-8 \(옛 파일 쪽\)$/m);
  });

  it('메모가 비어 있으면 블록만 보낸다', () => {
    const out = buildDiffNotePrompt({ ...base, note: '' });
    assert.ok(out.endsWith('</agentbridge-diff-note>'));
  });

  it('코드가 200자이면 말줄임표가 없고 201자이면 200자에서 자르고 …을 붙인다', () => {
    const at = 'a'.repeat(DIFF_CODE_MAX);
    assert.match(buildDiffNotePrompt({ ...base, code: at }), new RegExp(`^코드: ${at}$`, 'm'));
    const over = 'a'.repeat(DIFF_CODE_MAX + 1);
    assert.match(buildDiffNotePrompt({ ...base, code: over }), new RegExp(`^코드: ${'a'.repeat(DIFF_CODE_MAX)}…$`, 'm'));
  });

  it('여러 줄 코드는 개행을 접고 꺾쇠를 이스케이프해 블록이 깨지지 않게 한다', () => {
    const out = buildDiffNotePrompt({ ...base, code: 'if (a <\nb)' });
    assert.match(out, /^코드: if \(a &lt;\\nb\)$/m);
    assert.equal(out.split('\n').filter((l) => l.startsWith('코드:')).length, 1);
  });
});
