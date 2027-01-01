// 미리 빌드 vsix(spec/03 2.2절) → 저장소 루트의 ergane-darwin-arm64-<버전>-dev.<번호>.vsix. `npm run package`에 버전만 덮어 부른다
// (package.json은 고치지 않는다). core의 번호는 vscode:prepublish의 build-core.mjs가 ERGANE_DEV_NUMBER로 받는다.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { claimDevNumber } from './devBuild.mjs';
import { windows } from './platform/win.mjs';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
const number = claimDevNumber(repo);
const version = `${JSON.parse(readFileSync(join(repo, 'package.json'), 'utf8')).version}-dev.${number}`;
console.log(`package-extension-dev: ${version}`);
execFileSync(windows ? 'npm.cmd' : 'npm', ['run', 'package', '--', version, '--no-update-package-json'], {
  shell: windows,
  cwd: repo,
  stdio: 'inherit',
  env: { ...process.env, ERGANE_DEV_NUMBER: String(number) },
});
