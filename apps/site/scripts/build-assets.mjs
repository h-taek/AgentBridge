// 시연에 쓰는 앱 자산과 로고를 저장소 원본에서 다시 만든다: node apps/site/scripts/build-assets.mjs (저장소 루트에서)
// app.css = 데스크톱 앱의 실제 CSS를 .app 안에만 적용되게 감싼 것.
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { pathToFileURL } from 'node:url';
import { execFileSync } from 'node:child_process';
const SRC = 'apps/desktop/src/', OUT = 'apps/site/public/assets';
const files = ['theme/theme', 'ui/ui', 'overlays/overlays', 'overlays/search/search', 'shell/shell', 'panels/files/files', 'screens/memory/memory', 'screens/home/home', 'screens/graph/graph', 'tabs/session/session', 'tabs/browser/browser', 'tabs/browser/agent/agent', 'tabs/diff/diff', 'tabs/monitor/monitor', 'tabs/pr/pr', 'tabs/mobile/mobile'];
let frames = '', body = '';
for (const f of files) {
  let s = fs.readFileSync(`${SRC}${f}.css`, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
  s = s.replace(/@import[^;]+;/g, '').replace(/@keyframes[^{]+\{(?:[^{}]*\{[^{}]*\})*[^{}]*\}/g, (m) => { frames += m + '\n'; return ''; });
  if (f === 'theme/theme') s = s.replace(':root {', '& {').replace(/html,\s*body,\s*#root \{[^}]*\}/, '').replace(/(^|\n)body(::before)? \{[^}]*\}/g, '');
  body += `\n/* ${f}.css */\n${s}`;
}
fs.writeFileSync(`${OUT}/app.src.css`, `${frames}\n.app {\n${body}\n}\n`);
const esb = path.join('node_modules/.pnpm', fs.readdirSync('node_modules/.pnpm').filter((d) => d.startsWith('esbuild@')).sort().at(-1), 'node_modules/esbuild/bin/esbuild');
execFileSync(esb, [`${OUT}/app.src.css`, '--minify', '--target=safari16', `--outfile=${OUT}/app.css`], { stdio: 'inherit' });
fs.unlinkSync(`${OUT}/app.src.css`);
// graph.js = 데스크톱 앱의 코드 그래프 배치와 그리기 코드. 시연이 그대로 돌린다.
execFileSync(esb, ['--bundle', '--minify', '--format=iife', '--global-name=GRAPH', '--target=safari16', `--outfile=${OUT}/graph.js`], { input: `export { GraphScene } from './${SRC}screens/graph/scene'; export { createLayout } from './${SRC}screens/graph/layout'; export { folderOf } from './${SRC}screens/graph/style';`, stdio: ['pipe', 'inherit', 'inherit'] });
// board.js · board.css = 데스크톱과 익스텐션이 함께 쓰는 캐릭터 보드
const UI = 'packages/ui/src/board';
execFileSync(esb, ['--bundle', '--minify', '--format=iife', '--target=safari16', `--outfile=${OUT}/board.js`], { input: `import { mountBoard } from './${UI}/board'; import { drawSprite } from './${UI}/boardSprites'; import { hatFor } from './${UI}/boardHats'; Object.assign(window, { mountBoard, drawSprite, hatFor });`, stdio: ['pipe', 'inherit', 'inherit'] });
execFileSync(esb, [`${UI}/board.css`, '--minify', '--target=safari16', `--outfile=${OUT}/board.css`], { stdio: 'inherit' });
// monitor.js = 데스크톱 앱의 모니터 카드(Cards.tsx)와 칸 배치(layout.ts). 시연은 항목만 넘긴다. 문구는 모니터 것만 싣는다
{
  const desk = path.resolve('apps/desktop'), req = createRequire(`${desk}/package.json`), load = async (n) => (await import(pathToFileURL(req.resolve(n)).href));
  const { build } = await load('vite'), solid = (await load('vite-plugin-solid')).default;
  const entry = `${desk}/src/site-monitor.tsx`, i18n = `${desk}/src/site-i18n.ts`;
  const virtual = {
    [entry]: `import { For, createMemo } from 'solid-js'; import { createStore, reconcile } from 'solid-js/store'; import { render } from 'solid-js/web';
import { MonitorCard } from './tabs/monitor/Cards'; import { arrange, columnsFor, offset, rowsOf, span } from './tabs/monitor/layout';
export function mountMonitor(el, width) {
  const [store, setStore] = createStore({ items: [] }), cols = columnsFor(width);
  const off = render(() => { const tiles = createMemo(() => arrange(store.items, {}, cols));
    return <div class="mboard" style={{ width: span(cols) + 'px', height: span(rowsOf(tiles())) + 'px' }}><For each={store.items}>{(item) => <div class="mtile" style={{ left: offset(tiles()[item.key].x) + 'px', top: offset(tiles()[item.key].y) + 'px', width: span(tiles()[item.key].w) + 'px', height: span(tiles()[item.key].h) + 'px' }}><MonitorCard item={item} now={Date.now()} /><span class="rsz" /></div>}</For></div>; }, el);
  return { update: (items) => setStore('items', reconcile(items, { key: 'key' })), dispose: off };
}`,
    [i18n]: `import ko from './i18n/monitor.ko.json'; import en from './i18n/monitor.en.json';
export const language = () => (document.documentElement.lang === 'ko' ? 'ko' : 'en');
export const t = (key, vars = []) => (language() === 'ko' ? ko : en)[key.replace('monitor.', '')].replace(/\\{(\\d+)\\}/g, (_, i) => vars[i]);`,
  };
  await build({
    configFile: false, root: desk, logLevel: 'warn', publicDir: false,
    plugins: [{ name: 'site', enforce: 'pre', resolveId: (id) => (virtual[id] ? id : id.endsWith('/i18n') ? i18n : null), load: (id) => virtual[id] ?? null }, solid()],
    build: { target: 'safari16', outDir: path.resolve(OUT), emptyOutDir: false, copyPublicDir: false, lib: { entry, name: 'MONITOR', formats: ['iife'], fileName: () => 'monitor.js' } },
  });
}
// 이름 둘레는 바탕색으로 두른다. 시연 창의 바탕(site.css의 #212121 위 --stagebg)은 앱보다 밝다
// graph-night.js = 페이지 바탕(#0b0b0b)에 바로 그리는 같은 코드. 한 페이지에서 함께 쓰므로 전역 이름만 다르다
{
  const g = fs.readFileSync(`${OUT}/graph.js`, 'utf8');
  fs.writeFileSync(`${OUT}/graph.js`, g.replaceAll('#191919', '#272727'));
  fs.writeFileSync(`${OUT}/graph-night.js`, g.replaceAll('#191919', '#0b0b0b').replace(/\bvar GRAPH\s*=/, 'var SKY='));
}
const T = JSON.parse(fs.readFileSync('apps/desktop/vendor/symbols/symbol-icon-theme.json', 'utf8'));
const pick = { ts: T.fileExtensions.ts, md: T.fileExtensions.md, json: T.fileNames['package.json'] ?? T.fileExtensions.json, folder: T.folder, src: T.folderNames.src ?? T.folder, test: T.folderNames.tests ?? T.folder, py: T.fileExtensions.py };
for (const [k, id] of Object.entries(pick)) fs.copyFileSync(path.join('apps/desktop/vendor/symbols', T.iconDefinitions[id].iconPath), `${OUT}/fi-${k}.svg`);
for (const d of ['brand', 'logos']) fs.mkdirSync(`${OUT}/${d}`, { recursive: true });
for (const f of ['icon-dark.png', 'icon-dark.svg', 'icon-light.png', 'icon-light.svg', 'mark-dark.svg', 'mark-mono.svg']) fs.copyFileSync(`packages/assets/brand/${f}`, `${OUT}/brand/${f}`);
for (const f of ['claude', 'codex', 'agy', 'opencode', 'hermes']) fs.copyFileSync(`packages/assets/logos/${f}.svg`, `${OUT}/logos/${f}.svg`);
