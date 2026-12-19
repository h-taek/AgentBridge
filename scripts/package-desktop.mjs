// 데스크톱 앱 설치 파일(dmg)을 만든다(배포용, 발행은 하지 않는다). 익스텐션 vsix처럼 결과는 저장소 루트에 놓인다.
//   1. core 실행 파일을 배포 버전으로 만들어 데스크톱 자리에 둔다(build-core.mjs --desktop --dist)
//   2. 데스크톱 앱 묶음용 오픈소스 고지를 만든다(build-notice.mjs --desktop)
//   3. tauri build --bundles dmg → apps/desktop/src-tauri/target/release/bundle/dmg/AgentBridge_<ver>_aarch64.dmg
//      (CI=true: dmg 창 배치를 Finder에 AppleScript로 시키는 단계를 건너뛴다. 화면 없는 셸에서도 만들어진다)
//   4. 그 dmg를 저장소 루트의 agentbridge-desktop-darwin-arm64-<ver>.dmg로 옮겨 둔다
//
// 서명(spec/03 14절): 키체인에 'Developer ID Application' 인증서가 있으면 그것으로 서명하고 공증한다. 없으면 ad-hoc 서명이다
// (tauri.conf.json의 signingIdentity "-"). 인증서와 공증 자격 증명은 키체인에만 있고 저장소에 두지 않는다.
//   - core 실행 파일(묶음의 리소스)은 tauri가 서명하지 않으므로 묶기 전에 같은 인증서·hardened runtime·시각 도장으로 서명한다
//   - 공증은 notarytool 키체인 프로필 `apple-notary`(앱이 아니라 개발자 계정 단위라 프로젝트 공용)로 dmg를 내고 표를 dmg에 붙인다(stapler)
//     프로필 만들기: xcrun notarytool store-credentials apple-notary --apple-id <Apple ID> --team-id <팀 ID>
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
const run = (cmd, args, env = {}) => execFileSync(cmd, args, { cwd: repo, stdio: 'inherit', env: { ...process.env, ...env } });
const version = JSON.parse(readFileSync(join(repo, 'package.json'), 'utf8')).version;
const NOTARY_PROFILE = 'apple-notary';

/** 키체인의 Developer ID Application 서명 주체 이름. 없으면 null(둘 이상이면 첫 것). */
function developerId() {
  const out = execFileSync('security', ['find-identity', '-v', '-p', 'codesigning'], { encoding: 'utf8' });
  return out.match(/"(Developer ID Application: [^"]+)"/)?.[1] ?? null;
}

const identity = developerId();
console.log(`package-desktop: 서명 ${identity ?? 'ad-hoc (Developer ID Application 인증서 없음)'}`);

run('node', ['scripts/build-core.mjs', '--desktop', '--dist']);
if (identity) {
  const core = join(repo, 'apps/desktop/src-tauri/bin/agentbridge');
  run('codesign', ['--force', '--options', 'runtime', '--timestamp', '--sign', identity, core]);
}
run('node', ['scripts/build-notice.mjs', '--desktop']);
const tauriArgs = ['--filter', '@agentbridge/desktop', 'tauri', 'build', '--bundles', 'dmg'];
if (identity) tauriArgs.push('--config', JSON.stringify({ bundle: { macOS: { signingIdentity: identity } } }));
run('pnpm', tauriArgs, { CI: 'true' });

const built = join(repo, `apps/desktop/src-tauri/target/release/bundle/dmg/AgentBridge_${version}_aarch64.dmg`);
if (!existsSync(built)) throw new Error(`dmg가 없다: ${built}`);
// 묶음 전체(Info.plist·리소스 포함)가 서명됐는지 dmg 안의 앱으로 본다(dmg만 만들면 tauri가 bundle/macos의 앱을 지운다).
// 실행 파일만 서명된 묶음은 여기서 실패한다.
const mount = mkdtempSync(join(tmpdir(), 'agentbridge-dmg-'));
run('diskutil', ['image', 'attach', '--readOnly', '--mountOptions', 'nobrowse', '--mountPoint', mount, built]);
try {
  run('codesign', ['--verify', '--deep', '--strict', '--verbose=2', join(mount, 'AgentBridge.app')]);
} finally {
  run('diskutil', ['eject', mount]);
  rmSync(mount, { recursive: true, force: true });
}
if (identity) {
  run('xcrun', ['notarytool', 'submit', built, '--keychain-profile', NOTARY_PROFILE, '--wait']);
  run('xcrun', ['stapler', 'staple', built]);
  run('spctl', ['--assess', '--type', 'open', '--context', 'context:primary-signature', '--verbose=2', built]);
}
const out = join(repo, `agentbridge-desktop-darwin-arm64-${version}.dmg`);
rmSync(out, { force: true });
copyFileSync(built, out);
console.log(`package-desktop: ${out}`);
