// packages/ui 빌드:
//   - 짚기 스크립트(뷰어 페이지 안에서 도는 코드)를 dist/picker.js 하나로 번들한다.
//     core 실행 파일이 이 파일을 넣는다(crates/core/build.rs → assets::PICKER_JS).
//   - 뷰어 이동 계산(src/viewerNav), `@경로` 표기(src/mention), 운영체제별 규칙(src/platform), '폴더 없음' 이름(src/scratchpad), 문구 사전(src/messages)을 dist/<이름>.cjs로 낸다. 이 패키지는 "type": "module"이라 익스텐션 시험(mocha +
//     ts-node, CJS)이 원본(.ts)을 require하지 못한다. package.json exports의 require 조건이 이 파일을 가리킨다.
//     익스텐션 번들(esbuild)은 원본을 그대로 묶는다.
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
  absWorkingDir: root, // 번들 안 경로 주석이 부른 폴더에 따라 달라지지 않게(뷰어 골든이 길이를 본다)
});

for (const name of ['viewerNav', 'mention', 'platform', 'scratchpad', 'messages']) {
  await build({
    entryPoints: [root + `src/${name}/index.ts`],
    outfile: root + `dist/${name}.cjs`,
    bundle: true,
    format: 'cjs',
    platform: 'node',
    target: 'node20',
    legalComments: 'none',
    logLevel: 'warning',
    absWorkingDir: root, // 번들 안 경로 주석이 부른 폴더에 따라 달라지지 않게(뷰어 골든이 길이를 본다)
  });
}
