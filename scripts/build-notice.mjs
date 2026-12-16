#!/usr/bin/env node
// 제3자 라이선스 고지(NOTICE) 생성. 패키징 때 저장소 루트에 NOTICE를 만든다(spec/03 1절). 저장소에는 두지 않는다.
//   1. agentbridge 실행 파일에 링크되는 Rust 크레이트 전부(벤더 crates/vt100 포함)
//      — `cargo metadata --offline`의 resolve 그래프에서 agentbridge의 normal 의존만(빌드 의존·dev 의존은 뺀다),
//        이 기기의 호스트 플랫폼에 걸리는 것만 센다. 이름·버전·license 식과 각 크레이트 폴더의 라이선스 파일 원문.
//   2. VSIX에 실리는 npm 코드 — esbuild가 익스텐션 번들(src/extension.ts)·보드 웹뷰 번들(board.ts)에 실제로 넣은 패키지(metafile)와
//      out/vendor로 복사되는 xterm 에셋(apps/extension/vendor.mjs). 각 패키지의 라이선스 파일 원문.
// 라이선스 파일이 없는 패키지는 license 식과 저장소 주소만 적고 표준 오류에 목록을 낸다.
// 같은 원문(Apache-2.0 전문 등)은 처음 나온 자리에만 싣고 나머지는 그 자리를 가리킨다.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync, realpathSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';
import { XTERM_VENDOR } from '../apps/extension/vendor.mjs';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
const out = join(repo, 'NOTICE');

const LICENSE_FILE = /^(licen[sc]e|copying|notice|unlicense)/i;

/** 폴더 안의 라이선스 파일(LICENSE*·LICENCE*·COPYING*·NOTICE*·UNLICENSE*)과 매니페스트가 가리킨 파일. */
function licenseFiles(dir, declared) {
  const names = new Set(readdirSync(dir).filter((n) => LICENSE_FILE.test(n) && statSync(join(dir, n)).isFile()));
  if (declared && statSync(join(dir, declared), { throwIfNoEntry: false })?.isFile()) names.add(declared);
  return [...names].sort().map((name) => ({ name, text: readFileSync(join(dir, name), 'utf8').trim() }));
}

// ─── 1. Rust 크레이트 ───

function rustEntries() {
  const host = /^host: (.+)$/m.exec(execFileSync('rustc', ['-vV'], { encoding: 'utf8' }))?.[1];
  if (!host) throw new Error('rustc -vV에서 host를 읽지 못했다');
  const meta = JSON.parse(
    execFileSync('cargo', ['metadata', '--offline', '--format-version', '1', '--filter-platform', host], {
      cwd: repo,
      encoding: 'utf8',
      maxBuffer: 256 * 1024 * 1024,
    }),
  );
  const packages = new Map(meta.packages.map((p) => [p.id, p]));
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const members = new Set(meta.workspace_members);
  const root = meta.packages.find((p) => p.name === 'agentbridge' && members.has(p.id));
  if (!root) throw new Error('워크스페이스에 agentbridge 크레이트가 없다');

  // normal 의존(kind null)만 따라간다. build·dev 의존과 그것들의 의존은 실행 파일에 링크되지 않는다.
  const seen = new Set([root.id]);
  const stack = [root.id];
  while (stack.length > 0) {
    for (const dep of nodes.get(stack.pop()).deps) {
      if (seen.has(dep.pkg) || !dep.dep_kinds.some((k) => k.kind === null)) continue;
      seen.add(dep.pkg);
      stack.push(dep.pkg);
    }
  }
  // 우리 크레이트(워크스페이스 멤버)는 고지 대상이 아니다. 경로 의존인 벤더 crates/vt100은 멤버가 아니라 들어간다.
  return [...seen]
    .filter((id) => !members.has(id))
    .map((id) => packages.get(id))
    .map((p) => ({
      name: p.name,
      version: p.version,
      license: p.license ?? (p.license_file ? `see ${p.license_file}` : 'unknown'),
      repository: p.repository ?? p.homepage ?? '',
      files: licenseFiles(dirname(p.manifest_path), p.license_file),
    }))
    .sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version));
}

// ─── 2. npm 패키지 ───

/** 파일 경로가 속한 npm 패키지 폴더. node_modules 안이 아니면 null(우리 코드). */
function packageDirOf(file) {
  const m = [...file.matchAll(/node_modules\/((?:@[^/]+\/)?[^/]+)\//g)].at(-1);
  return m ? file.slice(0, m.index + 'node_modules/'.length + m[1].length) : null;
}

async function bundledPackageDirs() {
  const common = { absWorkingDir: repo, bundle: true, write: false, metafile: true, logLevel: 'silent' };
  // esbuild.mjs의 두 번들과 같은 입구다. 어떤 패키지가 들어가는지만 보므로 압축·소스맵 설정은 필요 없다.
  const builds = [
    { entryPoints: ['apps/extension/src/extension.ts'], platform: 'node', format: 'cjs', external: ['vscode'] },
    { entryPoints: ['packages/ui/src/board/board.ts'], platform: 'browser', format: 'iife' },
  ];
  const dirs = new Set();
  for (const b of builds) {
    const { metafile } = await build({ ...common, ...b });
    for (const input of Object.keys(metafile.inputs)) {
      const dir = packageDirOf(realpathSync(join(repo, input)));
      if (dir) dirs.add(dir);
    }
  }
  for (const [pkg] of XTERM_VENDOR) dirs.add(realpathSync(join(repo, 'apps/extension/node_modules', pkg)));
  return [...dirs];
}

function npmEntry(dir) {
  const pkg = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
  const license =
    typeof pkg.license === 'string'
      ? pkg.license
      : (pkg.license?.type ?? pkg.licenses?.map((l) => l.type ?? l).join(' OR ') ?? 'unknown');
  const repoField = typeof pkg.repository === 'string' ? pkg.repository : (pkg.repository?.url ?? '');
  return {
    name: pkg.name,
    version: pkg.version,
    license,
    repository: repoField.replace(/^git\+/, '') || pkg.homepage || '',
    files: licenseFiles(dir),
  };
}

// ─── NOTICE 쓰기 ───

const RULE = '='.repeat(78);
const THIN = '-'.repeat(78);
const seenText = new Map(); // 원문 해시 → 처음 실은 자리

function render(e) {
  const lines = [THIN, `${e.name} ${e.version}`, `License: ${e.license}`];
  if (e.repository) lines.push(`Source: ${e.repository}`);
  if (e.files.length === 0) lines.push('(No license file is shipped with this package.)');
  for (const f of e.files) {
    const hash = createHash('sha256').update(f.text).digest('hex');
    const label = `${e.name} ${e.version} ${f.name}`;
    const first = seenText.get(hash);
    lines.push('', `[${f.name}]`);
    if (first) {
      lines.push(`Same text as ${first} above.`);
    } else {
      seenText.set(hash, label);
      lines.push(f.text);
    }
  }
  return lines.join('\n');
}

const rust = rustEntries();
const npm = (await bundledPackageDirs()).map(npmEntry).sort((a, b) => a.name.localeCompare(b.name));

// 그래프 걸음이나 번들 입력 읽기가 틀어져 고지가 조용히 비면 패키징을 멈춘다 — 늘 들어가야 하는 것만 본다.
for (const [list, name] of [[rust, 'vt100'], [rust, 'tokio'], [npm, '@xterm/xterm']]) {
  if (!list.some((e) => e.name === name)) throw new Error(`build-notice: ${name}가 고지에 빠졌다`);
}

const doc = [
  'AgentBridge - Third-Party Notices',
  '',
  'AgentBridge is distributed under the MIT License (see LICENSE). This package also contains the third-party',
  'software listed below. Each component remains under its own license, reproduced in its entry.',
  '',
  `1. Rust crates linked into the agentbridge executable (${rust.length})`,
  `2. npm packages bundled into the extension (${npm.length})`,
  '',
  RULE,
  `1. Rust crates linked into the agentbridge executable (${rust.length})`,
  RULE,
  '',
  rust.map(render).join('\n\n'),
  '',
  RULE,
  `2. npm packages bundled into the extension (${npm.length})`,
  RULE,
  '',
  npm.map(render).join('\n\n'),
  '',
].join('\n');

writeFileSync(out, doc);

const missing = [...rust.map((e) => ['crate', e]), ...npm.map((e) => ['npm', e])].filter(([, e]) => e.files.length === 0);
for (const [kind, e] of missing) console.error(`build-notice: no license file — ${kind} ${e.name} ${e.version} (${e.license}) ${e.repository}`);
console.log(`build-notice: ${rust.length} crates, ${npm.length} npm packages, ${missing.length} without a license file → NOTICE`);
