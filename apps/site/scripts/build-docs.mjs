// Docs 본문(content/{ko,en}.md)을 화면이 읽는 docs-content.js와, 에이전트가 읽는 쪽마다의 .md와 llms.txt로 만든다: node apps/site/scripts/build-docs.mjs
import fs from 'node:fs';
const dir = new URL('..', import.meta.url).pathname, out = {};
for (const l of ['en', 'ko']) out[l] = fs.readFileSync(`${dir}content/${l}.md`, 'utf8').split(/^=== /m).slice(1).map((s) => { const n = s.indexOf('\n'), [id, group, title] = s.slice(0, n).split(' | '), [lead, ...rest] = s.slice(n + 1).trim().split('\n\n'); return { id: id.trim(), group, title, lead, body: rest.join('\n\n') }; });
const ids = (l) => out[l].map((p) => p.id), bad = [];
if (ids('en').join() !== ids('ko').join()) bad.push('두 언어의 쪽 순서가 다르다');
out.en.forEach((p, i) => { const f = (s) => (s.match(/^(## |> |@demo.*|\d+\. |- |\||```)/gm) ?? []).join(); if (f(p.body) !== f(out.ko[i].body)) bad.push(`${p.id}: 두 언어의 구조가 다르다`); });
for (const l of ['en', 'ko']) for (const p of out[l]) for (const [, to] of p.body.matchAll(/\]\(#\/([a-z]+)\)/g)) if (!ids(l).includes(to)) bad.push(`${l}/${p.id}: 없는 쪽 ${to}`);
if (bad.length) { console.error(bad.join('\n')); process.exit(1); }
fs.writeFileSync(`${dir}public/assets/docs-content.js`, `const DOCS = ${JSON.stringify(out)};\n`);

// 에이전트용 마크다운(spec/06 7절): 시연 표시를 빼고, 쪽 링크를 그 쪽의 .md 주소로 바꾼다.
const site = 'https://ergane.work', url = (l, id) => `${site}/docs/${l}/${id}.md`;
const md = (l, s) => s.replace(/^@demo.*\n+/gm, '').replace(/\]\(#\/([a-z]+)\)/g, (_, id) => `](${url(l, id)})`);
fs.rmSync(`${dir}public/docs`, { recursive: true, force: true });
for (const l of ['en', 'ko']) {
  fs.mkdirSync(`${dir}public/docs/${l}`, { recursive: true });
  for (const p of out[l]) fs.writeFileSync(`${dir}public/docs/${l}/${p.id}.md`, `# ${p.title}\n\n${md(l, `${p.lead}\n\n${p.body}`).trim()}\n`);
}
const list = (l) => out[l].map((p) => `- [${p.title}](${url(l, p.id)}): ${md(l, p.lead).replace(/\s+/g, ' ').trim()}`).join('\n');
fs.writeFileSync(`${dir}public/llms.txt`, `# Ergane\n\n> A macOS and Windows app and VS Code extension that run Claude Code, Codex and other coding agents side by side with shared context and memory.\n\n## Docs (English)\n\n${list('en')}\n\n## Docs (한국어)\n\n${list('ko')}\n`);
console.log(`${out.en.length}쪽`);
