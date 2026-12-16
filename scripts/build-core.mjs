#!/usr/bin/env node
// core 실행 파일 빌드.
//   1. packages/ui 빌드(짚기 스크립트 번들 → packages/ui/dist/picker.js, core가 실행 파일에 넣는다)
//   2. cargo build --release -p agentbridge (버전 문자열을 AGENTBRIDGE_BUILD_VERSION으로 넘겨 컴파일 시점에 박는다)
//   3. target/release/agentbridge → apps/extension/bin/agentbridge
//   4. agentbridge settings-schema > schemas/settings.schema.json (저장소 루트 — 매니페스트 기준 경로)
//
// 버전: 개발 빌드는 '<package.json version>+dev.<빌드 시각 UTC YYYYMMDDHHmmssSSS>.<무작위 4자>'(빌드마다 다르다),
// `--dist`면 배포 빌드라 semver만. cargo만으로 만든 빌드는 '<version>+dev.local'이다(crates/core/build.rs).
import { execFileSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { chmodSync, copyFileSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
const dist = process.argv.includes('--dist');

const semver = JSON.parse(readFileSync(join(repo, 'package.json'), 'utf8')).version;
const stamp = new Date().toISOString().replace(/[-:T.Z]/g, '').slice(0, 17);
const nonce = randomBytes(2).toString('hex');
const version = dist ? semver : `${semver}+dev.${stamp}.${nonce}`;

function run(cmd, args, opts = {}) {
  execFileSync(cmd, args, { cwd: repo, stdio: 'inherit', ...opts });
}

run(process.execPath, [join(repo, 'packages/ui/scripts/build.mjs')]);

run('cargo', ['build', '--release', '-p', 'agentbridge'], {
  env: { ...process.env, AGENTBRIDGE_BUILD_VERSION: version },
});

const binDir = join(repo, 'apps/extension/bin');
const exe = join(binDir, 'agentbridge');
mkdirSync(binDir, { recursive: true });
// 제자리에서 덮어쓰지 않고 새 파일로 바꿔 넣는다. 도는 개발 core가 같은 파일을 쓰고 있을 때 제자리에 쓰면
// macOS가 서명 캐시가 어긋난 새 실행을 SIGKILL로 죽인다(다른 창의 F5가 띄운 core가 돌 때).
const tmp = `${exe}.${process.pid}.tmp`;
copyFileSync(join(repo, 'target/release/agentbridge'), tmp);
chmodSync(tmp, 0o755);
renameSync(tmp, exe);

const schema = execFileSync(exe, ['settings-schema'], { encoding: 'utf8' });
mkdirSync(join(repo, 'schemas'), { recursive: true });
writeFileSync(join(repo, 'schemas/settings.schema.json'), schema);

console.log(`build-core: ${version} → apps/extension/bin/agentbridge, schemas/settings.schema.json`);
