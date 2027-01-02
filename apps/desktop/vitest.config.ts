import { defineConfig } from 'vitest/config';
import solid from 'vite-plugin-solid';

export default defineConfig({
  plugins: [solid()],
  resolve: { conditions: ['development', 'browser'] },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.{ts,tsx}'],
    setupFiles: ['./vitest.setup.ts'],
    // 화면 코드를 시험 안에서 불러오는 파일이 많아, 막 켠 기기(CI)에서는 첫 시험의 불러오기만 기본 시한 5초를 넘기도 한다.
    testTimeout: 20_000,
    // Monaco는 CSS를 함께 불러오는 ESM이라 노드가 바로 읽지 못한다.
    server: { deps: { inline: [/monaco-editor/] } },
  },
});
