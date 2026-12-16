import { defineConfig } from 'vite';
import solid from 'vite-plugin-solid';

// Tauri가 devUrl로 이 서버를 연다. 포트가 바뀌면 tauri.conf.json의 devUrl도 바꿔야 해서 고정한다.
export default defineConfig({
  plugins: [solid()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**'] },
  },
  build: {
    target: 'safari16',
    outDir: 'dist',
    emptyOutDir: true,
  },
});
