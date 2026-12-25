// Docs 본문(content/{ko,en}.md)을 화면이 읽는 docs-content.js로 묶는다: node apps/site/scripts/build-docs.mjs
import fs from 'node:fs';
const dir = new URL('..', import.meta.url).pathname, out = {};
for (const l of ['en', 'ko']) out[l] = fs.readFileSync(`${dir}content/${l}.md`, 'utf8').split(/^=== /m).slice(1).map((s) => { const n = s.indexOf('\n'), [id, group, title] = s.slice(0, n).split(' | '), [lead, ...rest] = s.slice(n + 1).trim().split('\n\n'); return { id: id.trim(), group, title, lead, body: rest.join('\n\n') }; });
const ids = (l) => out[l].map((p) => p.id), bad = [];
if (ids('en').join() !== ids('ko').join()) bad.push('두 언어의 쪽 순서가 다르다');
out.en.forEach((p, i) => { const f = (s) => (s.match(/^(## |> |@demo.*|\d+\. |- |\||```)/gm) ?? []).join(); if (f(p.body) !== f(out.ko[i].body)) bad.push(`${p.id}: 두 언어의 구조가 다르다`); });
for (const l of ['en', 'ko']) for (const p of out[l]) for (const [, to] of p.body.matchAll(/\]\(#\/([a-z]+)\)/g)) if (!ids(l).includes(to)) bad.push(`${l}/${p.id}: 없는 쪽 ${to}`);
if (bad.length) { console.error(bad.join('\n')); process.exit(1); }
fs.writeFileSync(`${dir}public/assets/docs-content.js`, `const DOCS = ${JSON.stringify(out)};\n`);
console.log(`${out.en.length}쪽`);
