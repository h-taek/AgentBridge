import { defineConfig } from 'vitest/config';
import solid from 'vite-plugin-solid';

export default defineConfig({
  plugins: [solid()],
  resolve: { conditions: ['development', 'browser'] },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.{ts,tsx}'],
    setupFiles: ['./vitest.setup.ts'],
    // Monaco는 CSS를 함께 불러오는 ESM이라 노드가 바로 읽지 못한다.
    server: { deps: { inline: [/monaco-editor/] } },
  },
});
