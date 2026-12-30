#!/usr/bin/env node
// 한글 입력을 직접 쳐 보는 페이지. 데스크톱 앱의 편집기(apps/desktop/src/tabs/editor/monaco/setup.ts)를 같은 설정으로 담은 HTML 파일
// 하나를 만든다. 앱과 같은 WebKit(Ergane 브라우저 탭, Safari)에서 연다.
//
//   node scripts/probe-editor-ime.mjs <만들 HTML 경로>
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const desktop = resolve(fileURLToPath(new URL('../apps/desktop', import.meta.url)));
const out = process.argv[2] && resolve(process.argv[2]);
if (!out) {
  console.error('사용법: probe-editor-ime.mjs <만들 HTML 경로>');
  process.exit(2);
}

const page = `<!doctype html>
<html lang="ko"><head><meta charset="utf-8"><title>편집기 한글 입력 시험</title><style>
 :root { --mono-font: ui-monospace, Menlo, monospace; --editor-font-size: 13px; --editor-line-height: 1.5; }
 html, body { margin: 0; height: 100%; background: #181818; color: #dadada; font: 13px/1.6 -apple-system, 'Apple SD Gothic Neo', sans-serif; }
 body { display: flex; flex-direction: column; gap: 10px; padding: 14px; box-sizing: border-box; }
 ol { margin: 0; padding-left: 20px; }
 #editor { flex: 1; min-height: 240px; position: relative; border: 1px solid #333; border-radius: 6px; }
 .ok { color: #7ec699; } .no { color: #f0a070; }
</style></head><body>
<div id="engine"></div>
<div>두벌식 자판으로 아래 편집기에 쳐 보세요. 볼 것: 글자가 깨지거나(낱자모) 두 번 들어가거나 빠지는지, 치는 동안 줄이 떨리는지.
<ol>
 <li>4번째 줄(# 뒤)에 <b>안녕하세요 반갑습니다 값을 읽고 닫았다</b>를 천천히 한 번, 빠르게 한 번</li>
 <li>마지막 글자를 조합하는 중에 바로 Enter · 방향키 · 마우스로 다른 곳 누르기</li>
 <li>2번째 줄 '안녕,' 바로 뒤에 치고, Backspace로 자모를 하나씩 지우기</li>
 <li>글을 골라 놓고 한글로 덮어 치기, ⌘Z로 되돌리기</li>
 <li>⌘F로 찾기 창을 열어 한글로 찾기</li>
</ol></div>
<div id="result"></div>
<div id="editor"></div>
<script type="module" src="./entry.ts"></script></body></html>`;

const entry = `
import * as s from ${JSON.stringify(join(desktop, 'src/tabs/editor/monaco/setup.ts'))};
import { setLanguage } from ${JSON.stringify(join(desktop, 'src/i18n/index.ts'))};
setLanguage('ko');
const host = document.getElementById('editor')!;
const model = s.createModel(['def greet(name):\\n    message = "안녕, " + name  # 인사말\\n    return message\\n# \\n\\nvalues = [1, 2, 3]\\n']);
const editor = s.createEditor(host, { model, wrap: true });
s.onKeys(editor, s.createFind(editor, host).keys);
void s.applyLanguage(s.monaco, model, 'a.py');
const result = document.getElementById('result')!;
const show = () => {
  const text = model.getValue();
  const jamo = /[\\u3131-\\u318e\\u1100-\\u11ff]/.test(text);
  const done = text.includes('안녕하세요 반갑습니다 값을 읽고 닫았다');
  result.textContent = (done ? '문장이 그대로 들어감' : '문장이 아직 없음') + (jamo ? ' · 낱자모 있음' : '');
  result.className = done && !jamo ? 'ok' : 'no';
};
model.onDidChangeContent(show);
show();
const webkit = !/Chrome|Chromium|Edg\\//.test(navigator.userAgent);
const engine = document.getElementById('engine')!;
engine.textContent = webkit ? '지금 창은 앱과 같은 WebKit 엔진입니다.' : '주의: 크롬 계열 엔진이라 앱과 입력 방식이 다릅니다. Ergane 브라우저 탭이나 Safari에서 여세요.';
engine.className = webkit ? 'ok' : 'no';
Object.assign(window, { ime: { editor, model, monaco: s.monaco } });
`;

const { build } = await import(pathToFileURL(createRequire(join(desktop, 'package.json')).resolve('vite')).href);
// 앱의 의존을 찾을 수 있게 앱 폴더 안에 잠깐 둔다.
const root = mkdtempSync(join(desktop, 'node_modules/.ime-'));
try {
  writeFileSync(join(root, 'index.html'), page);
  writeFileSync(join(root, 'entry.ts'), entry);
  await build({
    configFile: join(desktop, 'vite.config.ts'),
    root,
    base: './',
    logLevel: 'error',
    build: {
      outDir: join(root, 'out'),
      assetsInlineLimit: Number.MAX_SAFE_INTEGER,
      cssCodeSplit: false,
      modulePreload: false,
      chunkSizeWarningLimit: Infinity,
      rollupOptions: { output: { format: 'iife', inlineDynamicImports: true } },
    },
  });
  const assets = join(root, 'out/assets');
  const read = (ext) => readdirSync(assets).filter((f) => f.endsWith(ext) && !f.includes('worker')).map((f) => readFileSync(join(assets, f), 'utf8')).join('\n');
  const js = read('.js').replace(/<\/script/gi, '<\\/script');
  const html = readFileSync(join(root, 'out/index.html'), 'utf8')
    .replace(/<script[^>]*src="[^"]*"[^>]*><\/script>/g, '')
    .replace(/<link[^>]*stylesheet[^>]*>/g, '')
    .replace('</head>', () => `<style>${read('.css')}</style></head>`)
    .replace('</body>', () => `<script>${js}</script></body>`);
  mkdirSync(dirname(out), { recursive: true });
  writeFileSync(out, html);
  console.log(`${out} (${(html.length / 1e6).toFixed(1)}MB)`);
} finally {
  rmSync(root, { recursive: true, force: true });
}
