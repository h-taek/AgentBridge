import { expect, it } from 'vitest';
import { splitMarkdown } from './mdChunks';

// 잡는 결함: 큰 md를 나눠 그릴 때 글이 빠지거나, 코드 울타리의 가운데서 잘려 그 뒤가 모두 코드로(또는 코드가 글로) 보인다.
it('cuts at headings and blank lines, never inside a code fence', () => {
  const code = `\`\`\`\`js\n${'# not a heading\n\n```\n'.repeat(8)}\`\`\`\`\n`;
  const section = `# Title\n\n${'word '.repeat(6)}\n\n${code}\nafter\n\n`;
  const text = section.repeat(20);
  for (const size of [80, 200]) {
    const pieces = Array.from({ length: Math.ceil(text.length / 97) }, (_, i) => text.slice(i * 97, (i + 1) * 97));
    const chunks = splitMarkdown(pieces, size);
    expect(chunks.length).toBeGreaterThan(5);
    expect(chunks.join('')).toBe(text);
    for (const c of chunks) expect((c.match(/^````/gm) ?? []).length % 2).toBe(0);
  }
});

// 잡는 결함: 자를 자리가 없는 글(한 줄이 아주 길거나 울타리 하나가 아주 긴 파일)이 한 토막으로 남아 화면이 멈춘다.
it('still cuts text that has no good place', () => {
  const line = '가😀'.repeat(1000);
  const cut = splitMarkdown([line], 50);
  expect(cut.join('')).toBe(line);
  expect(Math.max(...cut.map((c) => c.length))).toBeLessThanOrEqual(250);
  const fenced = splitMarkdown([`~~~ts\n${'x = 1\n'.repeat(500)}~~~\ndone\n`], 50);
  expect(fenced.slice(0, -1).every((c) => c.startsWith('~~~ts\n') && c.trimEnd().endsWith('~~~'))).toBe(true);
  expect(fenced.join('').match(/x = 1/g)).toHaveLength(500);
});
