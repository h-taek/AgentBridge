// 뷰어 정답(golden) 생성 스크립트 — 2-6 작업 전용. B6에서 TS 뷰어를 지울 때 이 스크립트도 지운다(정답 파일은 남는다).
//
// 입력: 아래 케이스 목록(고정 문자열·고정 트리). 출력: crates/core/tests/golden/viewer/{stamp,resolve,serve}.json.
// 실행: `pnpm --filter @agentbridge/ui build && pnpm -r build && node scripts/golden/viewer.mjs`
// 다른 빌드로 만들 때: `AB_TS_ROOT=/메인/저장소 node scripts/golden/viewer.mjs` (그 저장소의 dist를 읽고 결과는 여기에 쓴다)
//
// 가린 칸(README 참고): 서버 출처 `http://127.0.0.1:<port>`는 `<origin>`으로 가린다. TS 쪽은 출처를
// `http://127.0.0.1:0`으로 넘기고, Rust는 실제 포트로 준다. 두 쪽 모두 같은 규칙으로 가려서 비교한다.
// 시각·시계는 이 정답에 쓰이지 않는다(Date를 쓰지 않는다).

import { mkdtempSync, mkdirSync, writeFileSync, symlinkSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { request } from 'node:http';
// TS 정답 모듈은 AB_TS_ROOT(이미 빌드된 TS 저장소 루트)에서 읽는다. 없으면 이 저장소. 출력은 항상 이 저장소에 쓴다.
const tsRoot = process.env.AB_TS_ROOT || resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const { stampLines, resolveServePath, resolveServedPage, startViewerServer } = await import(
  pathToFileURL(resolve(tsRoot, 'packages/core/dist/index.js')).href
);

const here = dirname(fileURLToPath(import.meta.url));
const outDir = resolve(here, '../../crates/core/tests/golden/viewer');
const pickerPath = resolve(tsRoot, 'packages/ui/dist/picker.js');
const ORIGIN_RE = /http:\/\/127\.0\.0\.1:\d+/g;
const mask = (s) => s.replace(ORIGIN_RE, '<origin>');

// ─── 1. 줄 도장 ───
const stampInputs = [
  ['plain', '<html>\n<body>\n<p>x</p>\n</body>\n</html>'],
  ['doctype-and-comment', '<!DOCTYPE html>\n<!-- <div> in comment\n<span>\n-->\n<div>a</div>'],
  ['attr-with-gt', '<div title="a>b" class=\'x>y\'>\n<p>t</p></div>'],
  ['multiline-tag', '<a\n  href="#"\n  data-x="1">link</a>\n<br/>'],
  ['raw-script', '<script>\nvar s = "<div>";\n</script>\n<p>after</p>'],
  ['raw-style-textarea-title', '<style>\np{}\n</style>\n<textarea>\n<b>\n</textarea>\n<title>T</title>'],
  ['self-closing-script', '<script src="a.js" />\n<p>x</p>'],
  ['unclosed-tag', 'hello\n<div class="a"\n'],
  ['lt-as-text', 'a < b\n<p>c</p>'],
  ['existing-stamp-kept', '<p data-ab-line="9">x</p>\n<div>y</div>'],
  ['uppercase-tags', '<DIV>\n<Span>a</Span>\n</DIV>'],
  ['korean-and-emoji', '<p>한글 😀\n</p>\n<p>둘째</p>'],
  ['unclosed-script', '<script>\nvar a = 1;\n<p>x</p>'],
  ['unclosed-comment', 'a\n<!-- never closed\n<p>x</p>'],
  ['tag-no-attr-namespace', '<svg:rect />\n<x-el a="1">\n</x-el>'],
  ['empty', ''],
];
const stamp = stampInputs.map(([name, input]) => ({ name, input, output: stampLines(input) }));
writeFileSync(join(outDir, 'stamp.json'), JSON.stringify({ cases: stamp }, null, 2) + '\n');

// ─── 2. 경로 판정 (resolveServePath, resolveServedPage) ───
const root = '/ws';
const resolveUrls = [
  '/docs/a.html',
  '/../etc/passwd',
  '/docs/../../etc/passwd',
  '/%2e%2e/etc/passwd',
  '/%2E%2E/etc/passwd',
  '/..%2fetc/passwd',
  '/.git/config',
  '/.env',
  '/a/.claude/settings.json',
  '/node_modules/x/index.js',
  '/a/node_modules/x.js',
  '/a.html?v=1#top',
  '/a%20b/%ED%95%9C%EA%B8%80.html',
  '/a%ZZ.html',
  '/a%00.html',
  '/x/./y/../z.css',
  '/',
  '',
  '//double//slash.html',
  '/%2e/a.html',
  '/a/%2e%2e/b.html',
  '/%E2%82%AC.css',
  '/bad%C3%28.html',
];
const resolveCases = resolveUrls.map((url) => {
  const p = resolveServePath(root, url);
  return { url, path: p };
});
// resolveServedPage: 같은 목록을 served에 넣고 확인
const served = ['/ws/docs/a.html', '/ws/a%20b/한글.html', '/ws/x/z.css'];
const servedCases = ['/docs/a.html', '/a%20b/%ED%95%9C%EA%B8%80.html', '/x/z.css', '/docs/b.html', '/../ws/docs/a.html?x'].map(
  (url) => ({ url, served, file: resolveServedPage(root, url.split(/[?#]/)[0], served) }),
);
writeFileSync(join(outDir, 'resolve.json'), JSON.stringify({ root, cases: resolveCases, servedCases }, null, 2) + '\n');

// ─── 3. HTTP 서빙 (Host·경로·심볼릭 링크·HEAD·메서드·줄 도장·picker) ───
const tree = {
  'index.html': '<html>\n<body>\n<p>home</p>\n</body>\n</html>\n',
  'sub/page.html': '<!DOCTYPE html>\n<html>\n<head>\n<link rel="stylesheet" href="style.css">\n</head>\n<body><img src="logo.png"></body>\n</html>',
  'sub/style.css': 'p{color:red}',
  'sub/logo.png': 'PNGDATA',
  'sub/data.bin': 'BIN',
  'sub/한글 파일.html': '<p>\n한글</p>',
  '.hidden/secret.html': '<p>hidden</p>',
  '.env': 'SECRET=1',
  'node_modules/pkg/index.js': 'x',
  'emptydir/.keep': '',
};
const outside = { 'secret.html': '<p>outside</p>' };
const links = [
  { at: 'escape.html', to: '../outside/secret.html' },
  { at: 'linked-dir', to: '../outside' },
  { at: 'hidden-link.html', to: '.hidden/secret.html' },
];

function materialize(base) {
  const r = join(base, 'root');
  const o = join(base, 'outside');
  for (const [rel, body] of Object.entries(tree)) {
    mkdirSync(dirname(join(r, rel)), { recursive: true });
    writeFileSync(join(r, rel), body);
  }
  mkdirSync(o, { recursive: true });
  for (const [rel, body] of Object.entries(outside)) writeFileSync(join(o, rel), body);
  for (const l of links) symlinkSync(l.to, join(r, l.at));
  return r;
}

function raw(port, { method = 'GET', path, host }) {
  return new Promise((ok, fail) => {
    const headers = host === undefined ? {} : { Host: host };
    const req = request({ host: '127.0.0.1', port, path, method, headers, setHost: false }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => {
        const buf = Buffer.concat(chunks);
        ok({ status: res.statusCode, contentType: res.headers['content-type'] ?? null, body: buf.toString('utf8'), bytes: buf.length });
      });
    });
    req.on('error', fail);
    req.end();
  });
}

const httpCases = [
  ['html-ok', 'GET', '/index.html', 'ok'],
  ['html-query-hash', 'GET', '/index.html?v=1#top', 'ok'],
  ['nested-html', 'GET', '/sub/page.html', 'ok'],
  ['css', 'GET', '/sub/style.css', 'ok'],
  ['png', 'GET', '/sub/logo.png', 'ok'],
  ['unknown-ext', 'GET', '/sub/data.bin', 'ok'],
  ['korean-name', 'GET', '/sub/%ED%95%9C%EA%B8%80%20%ED%8C%8C%EC%9D%BC.html', 'ok'],
  ['head-html', 'HEAD', '/index.html', 'ok'],
  ['post-405', 'POST', '/index.html', 'ok'],
  ['dotfile-403', 'GET', '/.env', 'ok'],
  ['hidden-dir-403', 'GET', '/.hidden/secret.html', 'ok'],
  ['node-modules-403', 'GET', '/node_modules/pkg/index.js', 'ok'],
  ['traversal-raw-403', 'GET', '/../outside/secret.html', 'ok'],
  ['traversal-encoded-403', 'GET', '/%2e%2e/outside/secret.html', 'ok'],
  ['symlink-escape-403', 'GET', '/escape.html', 'ok'],
  ['symlink-dir-escape-403', 'GET', '/linked-dir/secret.html', 'ok'],
  ['symlink-to-hidden-403', 'GET', '/hidden-link.html', 'ok'],
  ['directory-404', 'GET', '/emptydir', 'ok'],
  ['missing-404', 'GET', '/none.html', 'ok'],
  ['host-evil-403', 'GET', '/index.html', 'evil'],
  ['picker-js', 'GET', '/__agentbridge/picker.js', 'ok'],
];

const serveResults = [];
{
  const base = mkdtempSync(join(tmpdir(), 'ab-golden-viewer-'));
  const r = materialize(base);
  const s = await startViewerServer({ root: r, webviewOrigin: 'http://127.0.0.1:0', pickerPath });
  const hostOf = { ok: `127.0.0.1:${s.port}`, evil: 'evil.example', none: undefined };
  for (const [name, method, path, h] of httpCases) {
    const res = await raw(s.port, { method, path, host: hostOf[h] });
    serveResults.push({
      name,
      method,
      path,
      host: h,
      status: res.status,
      contentType: res.contentType,
      bodyBytes: res.bytes,
      body: res.contentType && res.contentType.startsWith('text/html') && res.status === 200 ? mask(res.body) : null,
    });
  }
  await s.close();
  rmSync(base, { recursive: true, force: true });
}
writeFileSync(
  join(outDir, 'serve.json'),
  JSON.stringify({ files: tree, outside, links, cases: serveResults }, null, 2) + '\n',
);

console.log(`stamp=${stamp.length} resolve=${resolveCases.length} served=${servedCases.length} http=${serveResults.length}`);
