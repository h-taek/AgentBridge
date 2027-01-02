// CI와 로컬에서 같은 임시 홈으로 두 Rust 워크스페이스를 차례로 시험한다.
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdtempSync, mkdirSync, rmSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { windows } from './platform/win.mjs';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
const home = mkdtempSync(join(tmpdir(), 'ergane-rust-tests-'));
const originalHome = homedir();
const env = {
  ...process.env,
  CARGO_HOME: process.env.CARGO_HOME || join(originalHome, '.cargo'),
  RUSTUP_HOME: process.env.RUSTUP_HOME || join(originalHome, '.rustup'),
  HOME: home,
  USERPROFILE: home,
  APPDATA: join(home, 'AppData', 'Roaming'),
  LOCALAPPDATA: join(home, 'AppData', 'Local'),
  CODEX_HOME: join(home, '.codex'),
  CLAUDE_CONFIG_DIR: join(home, '.claude'),
  HERMES_HOME: join(home, '.hermes'),
};
mkdirSync(env.APPDATA, { recursive: true });
mkdirSync(env.LOCALAPPDATA, { recursive: true });
try {
  const run = (cmd, args, runEnv = env) => {
    const result = spawnSync(cmd, args, { cwd: repo, env: runEnv, stdio: 'inherit' });
    if (result.error) throw result.error;
    if (result.status !== 0) throw new Error(`${cmd} failed (${result.status ?? result.signal})`);
  };
  if (!process.argv.includes('--desktop')) run('cargo', ['test', '--workspace', '--', '--test-threads=3']);
  if (!process.argv.includes('--core')) {
    const coreDir = resolve(repo, process.env.CARGO_TARGET_DIR || 'target');
    const exe = windows ? 'ergane.exe' : 'ergane';
    const core = join(coreDir, 'debug', exe);
    if (!existsSync(core)) throw new Error(`시험한 core 실행 파일이 없다: ${core}`);
    const bin = join(repo, 'apps/desktop/src-tauri/bin');
    mkdirSync(bin, { recursive: true });
    copyFileSync(core, join(bin, exe));
    run(process.execPath, ['scripts/build-notice.mjs', '--desktop']);
    // 데스크톱 시험은 함께 돌리면 포트를 쓰는 시험이 가끔 실패해 하나씩 돌린다.
    const desktopEnv = process.env.ERGANE_DESKTOP_TARGET_DIR
      ? { ...env, CARGO_TARGET_DIR: process.env.ERGANE_DESKTOP_TARGET_DIR } : env;
    run('cargo', ['test', '--manifest-path', 'apps/desktop/src-tauri/Cargo.toml', '--', '--test-threads=1'], desktopEnv);
  }
} finally {
  rmSync(home, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
}
