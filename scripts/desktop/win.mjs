// Windows x64 사용자 설치 파일을 만든다. 업데이트 서명과 latest.json은 macOS에서 만든다.
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { windowsAssetName } from '../desktopUpdate.mjs';
import { claimDevNumber } from '../devBuild.mjs';

const repo = resolve(fileURLToPath(new URL('../..', import.meta.url)));
const targetDir = resolve(repo, process.env.CARGO_TARGET_DIR || 'apps/desktop/src-tauri/target');
const release = JSON.parse(readFileSync(join(repo, 'apps/desktop/package.json'), 'utf8')).version;
const devNumber = process.argv.includes('--dev') ? claimDevNumber(repo) : null;
const version = devNumber === null ? release : `${release}-dev.${devNumber}`;
const buildEnv = { ...process.env };
delete buildEnv.TAURI_SIGNING_PRIVATE_KEY;
delete buildEnv.TAURI_SIGNING_PRIVATE_KEY_PASSWORD;
delete buildEnv.TAURI_SIGNING_PRIVATE_KEY_PATH;
const run = (cmd, args) => {
  const pnpmCli = cmd === 'pnpm' && /pnpm/i.test(process.env.npm_execpath || '') ? process.env.npm_execpath : null;
  execFileSync(pnpmCli ? process.execPath : cmd, pnpmCli ? [pnpmCli, ...args] : args, {
    cwd: repo, stdio: 'inherit', shell: cmd === 'pnpm' && !pnpmCli,
    env: { ...buildEnv, ...(devNumber === null ? {} : { ERGANE_DEV_NUMBER: String(devNumber) }) },
  });
};
run(process.execPath, ['scripts/build-core.mjs', '--desktop', '--dist']);
run(process.execPath, ['scripts/build-notice.mjs', '--desktop']);
const configDir = devNumber === null ? null : mkdtempSync(join(tmpdir(), 'ergane-tauri-'));
try {
  const args = ['--filter', '@ergane/desktop', 'tauri', 'build', '--target', 'x86_64-pc-windows-msvc', '--bundles', 'nsis'];
  if (configDir) {
    const config = join(configDir, 'dev.json');
    writeFileSync(config, JSON.stringify({ version }));
    args.push('--config', config);
  }
  run('pnpm', args);
} finally {
  if (configDir) rmSync(configDir, { recursive: true, force: true });
}
const built = join(targetDir, 'x86_64-pc-windows-msvc', 'release', 'bundle', 'nsis', `Ergane_${version}_x64-setup.exe`);
if (!existsSync(built)) throw new Error(`설치 파일이 없다: ${built}`);
const out = join(repo, windowsAssetName(version));
copyFileSync(built, out);
console.log(`package-desktop: ${out}`);
