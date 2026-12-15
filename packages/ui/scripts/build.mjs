// packages/ui 빌드: 짚기 스크립트(뷰어 페이지 안에서 도는 코드)를 dist/picker.js 하나로 번들한다.
// core 실행 파일이 이 파일을 넣는다(crates/core/build.rs → assets::PICKER_JS).
// esbuild는 저장소 루트의 개발 의존을 쓴다(이 패키지는 의존을 따로 두지 않는다).
import { build } from 'esbuild';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));

await build({
  entryPoints: [root + 'src/picker/index.ts'],
  outfile: root + 'dist/picker.js',
  bundle: true,
  format: 'iife',
  target: 'es2020',
  legalComments: 'none',
  logLevel: 'warning',
});
