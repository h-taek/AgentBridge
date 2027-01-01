#!/usr/bin/env node
// core 실행 파일 빌드.
//   1. packages/ui 빌드(짚기 스크립트 번들 → packages/ui/dist/picker.js, core가 실행 파일에 넣는다)
//   2. cargo build --release -p ergane (버전 문자열을 ERGANE_BUILD_VERSION으로 넘겨 컴파일 시점에 박는다)
//   3. target/release/ergane → 대상 자리에 둔다: 익스텐션 apps/extension/bin/ergane, 데스크톱 apps/desktop/src-tauri/bin/ergane
//   4. (익스텐션 대상만) ergane settings-schema > schemas/settings.schema.json (저장소 루트 — 매니페스트 기준 경로)
//
// 대상: `--extension`(기본), `--desktop`. 둘을 함께 줄 수 있다. 대상을 주지 않으면 익스텐션이라 익스텐션 패키징 흐름은 그대로다.
//
// 버전: core 버전은 Cargo.toml [workspace.package] version이다(spec/03 2.2절, 익스텐션 · 데스크톱 버전과 따로).
// 개발 빌드는 '<core 버전>+dev.<빌드 시각 UTC YYYYMMDDHHmmssSSS>.<무작위 4자>'(입력이 바뀔 때만 새로 짓는다),
// `--dist`면 배포 빌드라 semver만. 여기에 ERGANE_DEV_NUMBER가 있으면 발행 전 미리 빌드라 '<core 버전>-dev.<번호>'다(devBuild.mjs).
// cargo만으로 만든 빌드는 '<version>+dev.local'이다(crates/core/build.rs).
import { execFileSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { chmodSync, copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { coreVersion } from './devBuild.mjs';
import { windows } from './platform/win.mjs';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
const dist = process.argv.includes('--dist');
const wantDesktop = process.argv.includes('--desktop');
const wantExtension = process.argv.includes('--extension') || !wantDesktop;

const semver = coreVersion(repo);

function run(cmd, args, opts = {}) {
  execFileSync(cmd, args, { cwd: repo, stdio: 'inherit', ...opts });
}

run(process.execPath, [join(repo, 'packages/ui/scripts/build.mjs')]);

// 실행 파일에 들어가는 입력(crates 소스, Cargo 파일, 짚기 스크립트)의 지문. 지문이 지난 개발 빌드와 같으면
// 그 버전을 그대로 쓴다 — 같은 코드를 두 창에서 F5해도 버전이 같아 서로 core를 바꾸지 않는다(spec/03 2.2절).
function fingerprint() {
  const h = createHash('sha256');
  const walk = (dir) => {
    for (const e of readdirSync(dir, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) {
      const p = join(dir, e.name);
      if (e.isDirectory()) {
        if (e.name !== 'target') walk(p);
      } else if (e.isFile()) {
        h.update(relative(repo, p)).update('\0').update(readFileSync(p)).update('\0');
      }
    }
  };
  walk(join(repo, 'crates'));
  for (const f of ['Cargo.toml', 'Cargo.lock', 'package.json', 'packages/ui/dist/picker.js']) {
    const p = join(repo, f);
    h.update(f).update('\0');
    if (existsSync(p)) h.update(readFileSync(p));
  }
  return h.digest('hex');
}

function devVersion() {
  const record = join(repo, 'target/ergane-dev-version.json');
  const fp = fingerprint();
  try {
    const last = JSON.parse(readFileSync(record, 'utf8'));
    if (last.fingerprint === fp && typeof last.version === 'string' && last.version.startsWith(`${semver}+dev.`)) return last.version;
  } catch {}
  const stamp = new Date().toISOString().replace(/[-:T.Z]/g, '').slice(0, 17);
  const version = `${semver}+dev.${stamp}.${randomBytes(2).toString('hex')}`;
  mkdirSync(join(repo, 'target'), { recursive: true });
  writeFileSync(record, JSON.stringify({ fingerprint: fp, version }));
  return version;
}

const devNumber = process.env.ERGANE_DEV_NUMBER;
const version = !dist ? devVersion() : devNumber ? `${semver}-dev.${devNumber}` : semver;

const triple = windows ? 'x86_64-pc-windows-msvc' : null;
const exeName = windows ? 'ergane.exe' : 'ergane';
const targetDir = resolve(repo, process.env.CARGO_TARGET_DIR || 'target');
run('cargo', ['build', '--release', '-p', 'ergane', ...(triple ? ['--target', triple] : [])], {
  env: { ...process.env, ERGANE_BUILD_VERSION: version },
});

// 제자리에서 덮어쓰지 않고 새 파일로 바꿔 넣는다. 도는 개발 core가 같은 파일을 쓰고 있을 때 제자리에 쓰면
// macOS가 서명 캐시가 어긋난 새 실행을 SIGKILL로 죽인다(다른 창의 F5·개발 앱이 띄운 core가 돌 때).
function place(binDir) {
  const target = join(binDir, exeName);
  mkdirSync(binDir, { recursive: true });
  const tmp = `${target}.${process.pid}.tmp`;
  copyFileSync(join(targetDir, ...(triple ? [triple] : []), 'release', exeName), tmp);
  if (!windows) chmodSync(tmp, 0o755);
  if (windows && existsSync(target)) {
    const old = `${target}.old`;
    rmSync(old, { force: true });
    renameSync(target, old);
  }
  renameSync(tmp, target);
  return target;
}

const placed = [];
if (wantExtension) {
  const exe = place(join(repo, 'apps/extension/bin'));
  const schema = execFileSync(exe, ['settings-schema'], { encoding: 'utf8' });
  mkdirSync(join(repo, 'schemas'), { recursive: true });
  writeFileSync(join(repo, 'schemas/settings.schema.json'), schema);
  placed.push(`apps/extension/bin/${exeName}`, 'schemas/settings.schema.json');
}
if (wantDesktop) {
  place(join(repo, 'apps/desktop/src-tauri/bin'));
  placed.push(`apps/desktop/src-tauri/bin/${exeName}`);
}

console.log(`build-core: ${version} → ${placed.join(', ')}`);
