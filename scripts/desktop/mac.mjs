// 데스크톱 앱 설치 파일(dmg)을 만든다(배포용, 발행은 하지 않는다). 익스텐션 vsix처럼 결과는 저장소 루트에 놓인다.
//   1. core 실행 파일을 배포 버전으로 만들어 데스크톱 자리에 둔다(build-core.mjs --desktop --dist)
//   2. 데스크톱 앱 묶음용 오픈소스 고지를 만든다(build-notice.mjs --desktop)
//   3. tauri build --bundles dmg → apps/desktop/src-tauri/target/release/bundle/dmg/Ergane_<ver>_aarch64.dmg
//      (CI=true: dmg 창 배치를 Finder에 AppleScript로 시키는 단계를 건너뛴다. 화면 없는 셸에서도 만들어진다)
//   4. 그 dmg를 저장소 루트의 ergane-desktop-darwin-arm64-<ver>.dmg로 옮겨 둔다
//   5. (저장소 루트에 윈도우 설치 파일이 먼저 있어야 한다) 업데이트 서명 키가 키체인에 있으면(spec/03 14절) 앱도 남겨(--bundles app,dmg) 공증 표를 붙인 앱을 .app.tar.gz로 묶고
//      `tauri signer sign`으로 앱 버전을 함께 서명한 .sig를 만든 뒤 latest.json을 쓴다. 셋 다 저장소 루트에 놓인다. 키가 없으면 dmg만 만든다.
//      키: 키체인 일반 암호 TAURI_SIGNING_PRIVATE_KEY(비밀키 파일 내용) · TAURI_SIGNING_PRIVATE_KEY_PASSWORD
//
// `--dev`면 발행 전 미리 빌드다(spec/03 2.2절, devBuild.mjs): 앱 · core 버전 뒤에 `-dev.<번호>`를 붙이고 latest.json은 쓰지 않는다.
// macOS 묶음 정보(CFBundleShortVersionString · CFBundleVersion)는 숫자와 점만 받으므로 번호 없는 버전을 넣는다.
//
// 서명(spec/03 14절): 키체인에 'Developer ID Application' 인증서가 있으면 그것으로 서명하고 공증한다. 없으면 ad-hoc 서명이다
// (tauri.conf.json의 signingIdentity "-"). 인증서와 공증 자격 증명은 키체인에만 있고 저장소에 두지 않는다.
//   - core 실행 파일(묶음의 리소스)은 tauri가 서명하지 않으므로 묶기 전에 같은 인증서·hardened runtime·시각 도장으로 서명한다
//   - 공증은 notarytool 키체인 프로필 `apple-notary`(앱이 아니라 개발자 계정 단위라 프로젝트 공용)로 dmg를 내고 표를 dmg에 붙인다(stapler)
//     프로필 만들기: xcrun notarytool store-credentials apple-notary --apple-id <Apple ID> --team-id <팀 ID>
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assetName, windowsAssetName, latestJson } from '../desktopUpdate.mjs';
import { claimDevNumber } from '../devBuild.mjs';

const repo = resolve(fileURLToPath(new URL('../..', import.meta.url)));
const run = (cmd, args, env = {}) => {
  const childEnv = { ...process.env };
  if (process.env.ERGANE_TEST_SIGNING_KEY_FILE) {
    delete childEnv.TAURI_SIGNING_PRIVATE_KEY;
    delete childEnv.TAURI_SIGNING_PRIVATE_KEY_PASSWORD;
    delete childEnv.TAURI_SIGNING_PRIVATE_KEY_PATH;
  }
  execFileSync(cmd, args, { cwd: repo, stdio: 'inherit', env: { ...childEnv, ...env } });
};
// 데스크톱 버전(spec/03 2.2절). tauri.conf.json의 version이 이 파일을 가리킨다.
const release = JSON.parse(readFileSync(join(repo, 'apps/desktop/package.json'), 'utf8')).version;
const devNumber = process.argv.includes('--dev') ? claimDevNumber(repo) : null;
const version = devNumber === null ? release : `${release}-dev.${devNumber}`;
const NOTARY_PROFILE = 'apple-notary';

/** 키체인의 Developer ID Application 서명 주체 이름. 없으면 null(둘 이상이면 첫 것). */
function developerId() {
  const out = execFileSync('security', ['find-identity', '-v', '-p', 'codesigning'], { encoding: 'utf8' });
  return out.match(/"(Developer ID Application: [^"]+)"/)?.[1] ?? null;
}

/** 키체인 일반 암호. 없으면 null. */
function keychain(service) {
  try {
    return execFileSync('security', ['find-generic-password', '-s', service, '-w'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  } catch {
    return null;
  }
}

const testKeyPath = process.env.ERGANE_TEST_SIGNING_KEY_FILE;
const identity = testKeyPath ? null : developerId();
console.log(`package-desktop: 서명 ${identity ?? 'ad-hoc (Developer ID Application 인증서 없음)'}`);
const updateKey = testKeyPath ? readFileSync(testKeyPath, 'utf8').trim() : keychain('TAURI_SIGNING_PRIVATE_KEY');
const updateKeyPassword = testKeyPath ? (process.env.ERGANE_TEST_SIGNING_PASSWORD ?? '') : keychain('TAURI_SIGNING_PRIVATE_KEY_PASSWORD');
const updates = updateKey !== null && updateKeyPassword !== null;
// latest.json에는 두 운영체제가 함께 들어간다. 오래 걸리는 빌드와 공증 앞에서 본다.
const windowsInstaller = join(repo, windowsAssetName(version));
if (updates && devNumber === null && !existsSync(windowsInstaller)) throw new Error(`윈도우 설치 파일이 없다: ${windowsInstaller}`);
console.log(`package-desktop: 자동 업데이트 묶음 ${updates ? '만듦' : '안 만듦 (키체인에 업데이트 서명 키 없음)'}`);

console.log(`package-desktop: 버전 ${version}`);

run('node', ['scripts/build-core.mjs', '--desktop', '--dist'], devNumber === null ? {} : { ERGANE_DEV_NUMBER: String(devNumber) });
if (identity) {
  const core = join(repo, 'apps/desktop/src-tauri/bin/ergane');
  run('codesign', ['--force', '--options', 'runtime', '--timestamp', '--sign', identity, core]);
}
run('node', ['scripts/build-notice.mjs', '--desktop']);
const tauriArgs = ['--filter', '@ergane/desktop', 'tauri', 'build', '--bundles', updates ? 'app,dmg' : 'dmg'];
const macOS = identity ? { signingIdentity: identity } : {};
const config = identity ? { bundle: { macOS } } : {};
const plistDir = devNumber === null ? null : mkdtempSync(join(tmpdir(), 'ergane-plist-'));
if (plistDir) {
  const plist = join(plistDir, 'Info.plist');
  const keys = ['CFBundleShortVersionString', 'CFBundleVersion'].map((key) => `<key>${key}</key><string>${release}</string>`);
  writeFileSync(plist, `<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict>${keys.join('')}</dict></plist>\n`);
  Object.assign(config, { version, bundle: { macOS: { ...macOS, infoPlist: plist } } });
}
if (Object.keys(config).length > 0) tauriArgs.push('--config', JSON.stringify(config));
run('pnpm', tauriArgs, { CI: 'true' });
if (plistDir) rmSync(plistDir, { recursive: true, force: true });

const built = join(repo, `apps/desktop/src-tauri/target/release/bundle/dmg/Ergane_${version}_aarch64.dmg`);
if (!existsSync(built)) throw new Error(`dmg가 없다: ${built}`);
// 묶음 전체(Info.plist·리소스 포함)가 서명됐는지 dmg 안의 앱으로 본다(dmg만 만들면 tauri가 bundle/macos의 앱을 지운다).
// 실행 파일만 서명된 묶음은 여기서 실패한다.
const mount = mkdtempSync(join(tmpdir(), 'ergane-dmg-'));
run('diskutil', ['image', 'attach', '--readOnly', '--mountOptions', 'nobrowse', '--mountPoint', mount, built]);
try {
  run('codesign', ['--verify', '--deep', '--strict', '--verbose=2', join(mount, 'Ergane.app')]);
} finally {
  run('diskutil', ['eject', mount]);
  rmSync(mount, { recursive: true, force: true });
}
if (identity) {
  run('xcrun', ['notarytool', 'submit', built, '--keychain-profile', NOTARY_PROFILE, '--wait']);
  run('xcrun', ['stapler', 'staple', built]);
  run('spctl', ['--assess', '--type', 'open', '--context', 'context:primary-signature', '--verbose=2', built]);
}
const out = join(repo, assetName(version, 'dmg'));
rmSync(out, { force: true });
copyFileSync(built, out);
console.log(`package-desktop: ${out}`);

if (updates) {
  // 공증은 dmg로 냈다. 표는 dmg 안의 앱(같은 서명)에도 나오므로 묶기 전에 앱에 붙인다 — 업데이트로 받은 앱도 처음 열 때 막히지 않게.
  const app = join(repo, 'apps/desktop/src-tauri/target/release/bundle/macos/Ergane.app');
  if (!existsSync(app)) throw new Error(`앱이 없다: ${app}`);
  if (identity) run('xcrun', ['stapler', 'staple', app]);
  // 업데이터는 묶음의 첫 경로 칸(Ergane.app)을 떼고 푼다. macOS 확장 속성 파일(._*)은 넣지 않는다.
  const archive = join(repo, assetName(version, 'app.tar.gz'));
  rmSync(archive, { force: true });
  run('tar', ['-czf', archive, '-C', join(app, '..'), 'Ergane.app'], { COPYFILE_DISABLE: '1' });
  // 버전이 서명에 없거나 latest.json과 다르면 앱이 설치하지 않는다(tauri.conf.json의 requireSignedVersion).
  run('pnpm', ['--filter', '@ergane/desktop', 'tauri', 'signer', 'sign', '--app-version', version, archive], {
    TAURI_SIGNING_PRIVATE_KEY: updateKey,
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: updateKeyPassword,
  });
  if (devNumber !== null) {
    console.log(`package-desktop: ${archive}(.sig)`);
  } else {
    run('pnpm', ['--filter', '@ergane/desktop', 'tauri', 'signer', 'sign', '--app-version', version, windowsInstaller], {
      TAURI_SIGNING_PRIVATE_KEY: updateKey,
      TAURI_SIGNING_PRIVATE_KEY_PASSWORD: updateKeyPassword,
    });
    const signature = readFileSync(`${archive}.sig`, 'utf8').trim();
    const windowsSignature = readFileSync(`${windowsInstaller}.sig`, 'utf8').trim();
    const latest = join(repo, 'latest.json');
    writeFileSync(latest, JSON.stringify(latestJson({ version, signature, windowsSignature, pubDate: new Date().toISOString() }), null, 2) + '\n');
    console.log(`package-desktop: ${archive}(.sig), ${latest}`);
  }
}
