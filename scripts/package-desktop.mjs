// 데스크톱 앱 설치 파일(dmg)을 만든다(배포용, 발행은 하지 않는다). 익스텐션 vsix처럼 결과는 저장소 루트에 놓인다.
//   1. core 실행 파일을 배포 버전으로 만들어 데스크톱 자리에 둔다(build-core.mjs --desktop --dist)
//   2. 데스크톱 앱 묶음용 오픈소스 고지를 만든다(build-notice.mjs --desktop)
//   3. tauri build --bundles dmg → apps/desktop/src-tauri/target/release/bundle/dmg/AgentBridge_<ver>_aarch64.dmg
//      (CI=true: dmg 창 배치를 Finder에 AppleScript로 시키는 단계를 건너뛴다. 화면 없는 셸에서도 만들어진다)
//   4. 그 dmg를 저장소 루트의 agentbridge-desktop-darwin-arm64-<ver>.dmg로 옮겨 둔다
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, readFileSync, rmSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
const run = (cmd, args, env = {}) => execFileSync(cmd, args, { cwd: repo, stdio: 'inherit', env: { ...process.env, ...env } });
const version = JSON.parse(readFileSync(join(repo, 'package.json'), 'utf8')).version;

run('node', ['scripts/build-core.mjs', '--desktop', '--dist']);
run('node', ['scripts/build-notice.mjs', '--desktop']);
run('pnpm', ['--filter', '@agentbridge/desktop', 'tauri', 'build', '--bundles', 'dmg'], { CI: 'true' });

const built = join(repo, `apps/desktop/src-tauri/target/release/bundle/dmg/AgentBridge_${version}_aarch64.dmg`);
if (!existsSync(built)) throw new Error(`dmg가 없다: ${built}`);
const out = join(repo, `agentbridge-desktop-darwin-arm64-${version}.dmg`);
rmSync(out, { force: true });
copyFileSync(built, out);
console.log(`package-desktop: ${out}`);
