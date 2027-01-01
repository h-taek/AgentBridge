#!/usr/bin/env node
// 제3자 라이선스 고지(NOTICE) 생성. 패키징 때 대상별 NOTICE를 만든다(spec/03 1절). 저장소에는 두지 않는다.
// 대상: `--extension`(기본), `--desktop`. 둘을 함께 줄 수 있다. 대상을 주지 않으면 익스텐션이라 익스텐션 패키징 흐름
// (vscode:prepublish)은 데스크톱 의존(cargo·vite)을 전혀 건드리지 않는다.
//
// 저장소 루트 NOTICE(익스텐션 패키지용, `--extension`):
//   1. ergane 실행 파일에 링크되는 Rust 크레이트 전부(벤더 crates/vt100 포함)
//      — `cargo metadata --offline`의 resolve 그래프에서 ergane의 normal 의존만(빌드 의존·dev 의존은 뺀다),
//        이 기기의 호스트 플랫폼에 걸리는 것만 센다. 이름·버전·license 식과 각 크레이트 폴더의 라이선스 파일 원문.
//   2. VSIX에 실리는 npm 코드 — esbuild가 익스텐션 번들(src/extension.ts)·보드 웹뷰 번들(board.ts)에 실제로 넣은 패키지(metafile)와
//      out/vendor로 복사되는 xterm 에셋(apps/extension/vendor.mjs). 각 패키지의 라이선스 파일 원문.
//
// apps/desktop/src-tauri/resources/NOTICE(데스크톱 앱 묶음용, `--desktop`). 먼저 데스크톱 Cargo 의존을 내려받아(`cargo fetch --locked`) 둔다:
//   1. ergane 실행 파일의 Rust 크레이트(위 1)와 데스크톱 앱(apps/desktop/src-tauri)에 링크되는 Rust 크레이트. 같은 이름·버전은 한 번만 싣는다.
//   2. 데스크톱 프런트 번들(vite 빌드)에 실제로 들어간 npm 패키지. vite 빌드의 모듈 그래프에서 읽는다.
//   3. 데스크톱 앱 소스에 옮겨 담은 코드(PORTED): serve-sim 0.1.47(Apache-2.0)의 iOS 시뮬레이터 화면 받기·전원 단추. 옮긴 소스 파일 머리에도
//      같은 출처를 적는다. 라이선스 원문은 Rust 크레이트 절의 Apache-2.0 전문(같은 원문)을 가져다 싣는다.
//      Symbols 0.0.26(MIT)의 파일 트리 아이콘·대응표(apps/desktop/vendor/symbols). 라이선스 원문은 함께 옮긴 LICENSE 파일이다.
//
// 라이선스 파일이 없는 패키지는 license 식과 저장소 주소만 적고 표준 오류에 목록을 낸다.
// 같은 원문(Apache-2.0 전문 등)은 문서마다 처음 나온 자리에만 싣고 나머지는 그 자리를 가리킨다.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdirSync, readdirSync, readFileSync, realpathSync, statSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { build } from 'esbuild';
import { XTERM_VENDOR } from '../apps/extension/vendor.mjs';
import { windows, rustTarget } from './platform/win.mjs';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
const wantDesktop = process.argv.includes('--desktop');
const wantExtension = process.argv.includes('--extension') || !wantDesktop;
const out = join(repo, 'NOTICE');
const desktop = join(repo, 'apps/desktop');
const desktopOut = join(desktop, 'src-tauri/resources/NOTICE');

const LICENSE_FILE = /^(licen[sc]e|copying|notice|unlicense)/i;

/**
 * 앱 소스에 옮겨 담은 외부 코드. 번들되는 패키지가 아니라 우리 소스에 들어온 것이라 cargo·npm 그래프에 나오지 않아 여기에 적는다.
 * `src`는 옮긴 위치다(소스 머리의 고지와 같은 내용).
 */
const PORTED = [
  {
    name: 'serve-sim',
    version: '0.1.47',
    license: 'Apache-2.0',
    repository: 'https://github.com/EvanBacon/serve-sim',
    holder: 'Evan Bacon',
    note: [
      'Modified: ported to Rust (objc2) and adapted for the Ergane desktop app (Mobile tab).',
      'Ported parts: Sources/SimNative/FrameCapture.swift, SimFrameworks.swift, Xcode.swift, VideoEncoder.swift and the lock button of',
      'HIDInjector.swift; Sources/SimNativeSupport/FramebufferSurfaceSelector.swift, DeviceDisplaySizes.swift.',
      'Located in apps/desktop/src-tauri/src/mobile/ios_capture.rs and ios_power.rs.',
    ],
    /** 라이선스 식에 맞는 전문을 찾을 표식. */
    licenseMarker: /Apache License\s+Version 2\.0, January 2004/,
  },
  {
    name: 'vscode-symbols',
    version: '0.0.26',
    license: 'MIT',
    repository: 'https://github.com/miguelsolorio/vscode-symbols',
    holder: 'Miguel Solorio',
    note: [
      'Unmodified: file and folder icons (src/icons) and the icon theme mapping (src/symbol-icon-theme.json) of the Symbols icon theme.',
      'Located in apps/desktop/vendor/symbols; used by the file tree of the Ergane desktop app.',
    ],
    /** 함께 옮긴 라이선스 파일(저장소 루트 기준). */
    licenseFile: 'apps/desktop/vendor/symbols/LICENSE',
  },
];

/**
 * 옮겨 담은 코드의 고지 항목. `licenseFile`이 있으면 그 파일 원문을, 없으면 같은 문서의 Rust 크레이트 항목에서 `licenseMarker`에 맞는
 * 전문을 가져온다(없으면 패키징을 멈춘다).
 */
function portedEntries(rustList) {
  return PORTED.map((p) => {
    const text = p.licenseFile
      ? readFileSync(join(repo, p.licenseFile), 'utf8').trim()
      : rustList.flatMap((e) => e.files).find((f) => p.licenseMarker.test(f.text))?.text;
    if (!text) throw new Error(`build-notice: ${p.name}의 ${p.license} 전문을 크레이트 항목에서 찾지 못했다`);
    return {
      name: p.name,
      version: p.version,
      license: p.license,
      repository: p.repository,
      note: [`Copyright (c) ${p.holder}`, ...p.note],
      files: [{ name: p.licenseFile ? 'LICENSE' : 'LICENSE (Apache License 2.0)', text }],
    };
  });
}

/** 폴더 안의 라이선스 파일(LICENSE*·LICENCE*·COPYING*·NOTICE*·UNLICENSE*)과 매니페스트가 가리킨 파일. */
function licenseFiles(dir, declared) {
  const names = new Set(readdirSync(dir).filter((n) => LICENSE_FILE.test(n) && statSync(join(dir, n)).isFile()));
  if (declared && statSync(join(dir, declared), { throwIfNoEntry: false })?.isFile()) names.add(declared);
  return [...names].sort().map((name) => ({ name, text: readFileSync(join(dir, name), 'utf8').trim() }));
}

// ─── 1. Rust 크레이트 ───

/** 데스크톱 앱의 대상. 이 플랫폼의 의존만 내려받고 읽는다(필요 없는 플랫폼 의존 때문에 오프라인 개발 실행이 깨지지 않게). */
const DESKTOP_TARGET = rustTarget;

/**
 * `rootName` 크레이트(manifest가 가리키는 워크스페이스의 멤버)에 링크되는 Rust 크레이트. manifest가 없으면 저장소 루트 워크스페이스다.
 * `target`이 없으면 이 기기의 호스트 플랫폼에 걸리는 것만 센다.
 */
function rustEntries(rootName, manifest, target) {
  const host = target ?? /^host: (.+)$/m.exec(execFileSync('rustc', ['-vV'], { encoding: 'utf8' }))?.[1];
  if (!host) throw new Error('rustc -vV에서 host를 읽지 못했다');
  const meta = JSON.parse(
    execFileSync(
      'cargo',
      ['metadata', '--offline', '--format-version', '1', '--filter-platform', host, ...(manifest ? ['--manifest-path', manifest] : [])],
      { cwd: repo, encoding: 'utf8', maxBuffer: 256 * 1024 * 1024 },
    ),
  );
  const packages = new Map(meta.packages.map((p) => [p.id, p]));
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const members = new Set(meta.workspace_members);
  const root = meta.packages.find((p) => p.name === rootName && members.has(p.id));
  if (!root) throw new Error(`워크스페이스에 ${rootName} 크레이트가 없다`);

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
  // 우리 크레이트는 고지 대상이 아니다. 데스크톱 워크스페이스에서는 crates/platform · shared가 멤버가 아니라 이름으로 가린다.
  // 경로 의존인 벤더 crates/vt100은 들어간다.
  return [...seen]
    .map((id) => packages.get(id))
    .filter((p) => !members.has(p.id) && !(p.source === null && p.name.startsWith('ergane')))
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
  file = file.replaceAll('\\', '/');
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

/** 데스크톱 프런트를 vite로 빌드하며(메모리에만) 모듈 그래프에 든 npm 패키지 폴더를 읽는다. */
async function desktopPackageDirs() {
  const viteEntry = createRequire(join(desktop, 'package.json')).resolve('vite');
  const { build } = await import(pathToFileURL(viteEntry).href);
  const dirs = new Set();
  await build({
    root: desktop,
    logLevel: 'silent',
    build: { write: false },
    plugins: [
      {
        name: 'collect-module-ids',
        buildEnd() {
          for (const id of this.getModuleIds()) {
            const dir = packageDirOf(id.split('?')[0]);
            if (dir) dirs.add(realpathSync(dir));
          }
        },
      },
    ],
  });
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

/** 문서 하나를 쓰는 렌더러. 같은 원문은 그 문서에서 처음 나온 자리에만 싣는다. */
function makeRenderer() {
  const seenText = new Map(); // 원문 해시 → 처음 실은 자리
  return function render(e) {
    const lines = [THIN, `${e.name} ${e.version}`, `License: ${e.license}`];
    if (e.repository) lines.push(`Source: ${e.repository}`);
    if (e.note) lines.push(...e.note);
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
  };
}

/** 그래프 걸음이나 번들 입력 읽기가 틀어져 고지가 조용히 비면 패키징을 멈춘다 — 늘 들어가야 하는 것만 본다. */
function requireEntries(pairs) {
  for (const [list, name] of pairs) {
    if (!list.some((e) => e.name === name)) throw new Error(`build-notice: ${name}가 고지에 빠졌다`);
  }
}

/** 제목·소개·두 절(Rust 크레이트, npm 패키지)로 문서 하나를 만든다. */
function compose({ title, product, rustTitle, npmTitle, rust, npm, portedTitle, ported = [] }) {
  const render = makeRenderer();
  // 같은 원문은 처음 나온 자리에만 싣는다 — 절 순서대로 그려야 Apache-2.0 전문이 크레이트 절에 먼저 실린다.
  const rustText = rust.map(render).join('\n\n');
  const npmText = npm.map(render).join('\n\n');
  const portedTail = ported.length
    ? ['', RULE, `3. ${portedTitle} (${ported.length})`, RULE, '', ported.map(render).join('\n\n'), '']
    : [];
  return [
    `${title} - Third-Party Notices`,
    '',
    'Ergane is distributed under the MIT License (see LICENSE). This package also contains the third-party',
    'software listed below. Each component remains under its own license, reproduced in its entry.',
    '',
    `1. ${rustTitle} (${rust.length})`,
    `2. ${npmTitle} (${npm.length})`,
    ...(ported.length ? [`3. ${portedTitle} (${ported.length})`] : []),
    '',
    RULE,
    `1. ${rustTitle} (${rust.length})`,
    RULE,
    '',
    rustText,
    '',
    RULE,
    `2. ${npmTitle} (${npm.length})`,
    RULE,
    '',
    npmText,
    '',
    ...portedTail,
  ].join('\n');
}

const sortByName = (a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version);

const rust = rustEntries('ergane', undefined, windows ? rustTarget : undefined);
const reported = new Set();
let missingCount = 0;
function reportMissing(entries, kind) {
  for (const e of entries.filter((x) => x.files.length === 0)) {
    const line = `build-notice: no license file — ${kind} ${e.name} ${e.version} (${e.license}) ${e.repository}`;
    if (!reported.has(line)) console.error(line);
    reported.add(line);
  }
}

if (wantExtension) {
  // 저장소 루트 NOTICE — 익스텐션 패키지용.
  const npm = (await bundledPackageDirs()).map(npmEntry).sort((a, b) => a.name.localeCompare(b.name));
  requireEntries([[rust, 'vt100'], [rust, 'tokio'], [npm, '@xterm/xterm']]);
  writeFileSync(
    out,
    compose({
      title: 'Ergane',
      rustTitle: 'Rust crates linked into the ergane executable',
      npmTitle: 'npm packages bundled into the extension',
      rust,
      npm,
    }),
  );
  reportMissing(rust, 'crate');
  reportMissing(npm, 'npm');
  missingCount = [...rust, ...npm].filter((e) => e.files.length === 0).length;
  console.log(`build-notice: ${rust.length} crates, ${npm.length} npm packages, ${missingCount} without a license file → NOTICE`);
}

if (wantDesktop) {
  // apps/desktop/src-tauri/resources/NOTICE — 데스크톱 앱 묶음용(ergane 실행 파일을 함께 싣는다).
  // cargo metadata --offline이 읽을 크레이트 소스를 먼저 받아 둔다(이미 있으면 바로 끝난다).
  execFileSync('cargo', ['fetch', '--locked', '--target', DESKTOP_TARGET, '--manifest-path', 'apps/desktop/src-tauri/Cargo.toml'], {
    cwd: repo,
    stdio: 'inherit',
  });
  const desktopRust = [
    ...new Map(
      [...rust, ...rustEntries('ergane-desktop', 'apps/desktop/src-tauri/Cargo.toml', DESKTOP_TARGET)].map((e) => [`${e.name}@${e.version}`, e]),
    ).values(),
  ].sort(sortByName);
  const desktopNpm = (await desktopPackageDirs()).map(npmEntry).sort((a, b) => a.name.localeCompare(b.name));
  requireEntries([[desktopRust, 'vt100'], [desktopRust, 'tauri'], [desktopRust, 'tokio'], [desktopNpm, 'solid-js']]);
  mkdirSync(dirname(desktopOut), { recursive: true });
  writeFileSync(
    desktopOut,
    compose({
      title: 'Ergane Desktop',
      rustTitle: 'Rust crates linked into the ergane executable and the desktop app',
      npmTitle: 'npm packages bundled into the desktop app front end',
      rust: desktopRust,
      npm: desktopNpm,
      portedTitle: 'Third-party code ported into the desktop app source',
      ported: portedEntries(desktopRust),
    }),
  );
  reportMissing(desktopRust, 'crate');
  reportMissing(desktopNpm, 'npm');
  const desktopMissing = [...desktopRust, ...desktopNpm].filter((e) => e.files.length === 0).length;
  console.log(`build-notice: ${desktopRust.length} crates, ${desktopNpm.length} npm packages, ${desktopMissing} without a license file → apps/desktop/src-tauri/resources/NOTICE`);
}
