import { readFileSync } from 'node:fs';
import { defineConfig } from 'vite';
import solid from 'vite-plugin-solid';

// 개발 서버의 문서에는 Tauri의 CSP가 붙지 않아(research 13 6절) 워크스페이스 HTML iframe이 바깥 출처로 이동하는 것을 막는
// `frame-src`가 개발에서만 빠진다. 묶음의 CSP(tauri.conf.json)에서 그 지시문만 꺼내 같은 값으로 붙인다. 나머지 지시문은 개발 서버의
// 인라인 스크립트·HMR 웹소켓과 맞지 않아 붙이지 않는다.
function frameSrc(): string {
  const conf = JSON.parse(readFileSync(new URL('./src-tauri/tauri.conf.json', import.meta.url), 'utf8')) as {
    app: { security: { csp: string } };
  };
  const directive = conf.app.security.csp.split(';').map((d) => d.trim()).find((d) => d.startsWith('frame-src '));
  if (!directive) throw new Error('tauri.conf.json의 CSP에 frame-src가 없다');
  return directive;
}

// Tauri가 devUrl로 이 서버를 연다. 포트가 바뀌면 tauri.conf.json의 devUrl도 바꿔야 해서 고정한다.
export default defineConfig({
  plugins: [solid()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    headers: { 'Content-Security-Policy': frameSrc() },
    watch: { ignored: ['**/src-tauri/**'] },
  },
  build: {
    target: 'safari16',
    outDir: 'dist',
    emptyOutDir: true,
  },
});
