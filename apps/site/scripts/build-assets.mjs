// 시연에 쓰는 앱 자산과 로고를 저장소 원본에서 다시 만든다: node apps/site/scripts/build-assets.mjs (저장소 루트에서)
// app.css = 데스크톱 앱의 실제 CSS를 .app 안에만 적용되게 감싼 것.
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
const SRC = 'apps/desktop/src/', OUT = 'apps/site/public/assets';
const files = ['theme/theme', 'ui/ui', 'overlays/overlays', 'overlays/search/search', 'shell/shell', 'panels/files/files', 'screens/memory/memory', 'screens/home/home', 'tabs/session/session', 'tabs/browser/browser', 'tabs/browser/agent/agent', 'tabs/diff/diff', 'tabs/monitor/monitor', 'tabs/pr/pr', 'tabs/mobile/mobile'];
let frames = '', body = '';
for (const f of files) {
  let s = fs.readFileSync(`${SRC}${f}.css`, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
  s = s.replace(/@import[^;]+;/g, '').replace(/@keyframes[^{]+\{(?:[^{}]*\{[^{}]*\})*[^{}]*\}/g, (m) => { frames += m + '\n'; return ''; });
  if (f === 'theme/theme') s = s.replace(':root {', '& {').replace(/html,\s*body,\s*#root \{[^}]*\}/, '').replace(/(^|\n)body(::before)? \{[^}]*\}/g, '');
  body += `\n/* ${f}.css */\n${s}`;
}
fs.writeFileSync(`${OUT}/app.src.css`, `${frames}\n.app {\n${body}\n}\n`);
const esb = path.join('node_modules/.pnpm', fs.readdirSync('node_modules/.pnpm').filter((d) => d.startsWith('esbuild@')).sort().at(-1), 'node_modules/esbuild/bin/esbuild');
execFileSync(esb, [`${OUT}/app.src.css`, '--target=safari16', `--outfile=${OUT}/app.css`], { stdio: 'inherit' });
fs.unlinkSync(`${OUT}/app.src.css`);
const T = JSON.parse(fs.readFileSync('apps/desktop/vendor/symbols/symbol-icon-theme.json', 'utf8'));
const pick = { ts: T.fileExtensions.ts, md: T.fileExtensions.md, json: T.fileNames['package.json'] ?? T.fileExtensions.json, folder: T.folder, src: T.folderNames.src ?? T.folder, test: T.folderNames.tests ?? T.folder, py: T.fileExtensions.py };
for (const [k, id] of Object.entries(pick)) fs.copyFileSync(path.join('apps/desktop/vendor/symbols', T.iconDefinitions[id].iconPath), `${OUT}/fi-${k}.svg`);
for (const d of ['brand', 'logos']) fs.mkdirSync(`${OUT}/${d}`, { recursive: true });
for (const f of ['icon-dark.png', 'icon-dark.svg', 'icon-light.png', 'icon-light.svg', 'mark-dark.svg', 'mark-mono.svg']) fs.copyFileSync(`packages/assets/brand/${f}`, `${OUT}/brand/${f}`);
for (const f of ['claude', 'codex', 'agy']) fs.copyFileSync(`packages/assets/logos/${f}.svg`, `${OUT}/logos/${f}.svg`);
