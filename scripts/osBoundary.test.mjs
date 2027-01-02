// 운영체제를 묻는 조건이 정한 자리 밖에 없는지 본다(spec/03 15.1 · 15.2절).
//
// 옮기는 동안의 예외는 osBoundary.allow.json에 스레드별로 적는다. 조건을 없앴으면 자기 묶음에서 그 파일을 뺀다(남겨 두면 실패한다).
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, it } from 'node:test';
import { fileURLToPath } from 'node:url';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));

/** 조건을 둘 수 있는 자리. */
const PLACES = [
  /^crates\/platform\//,
  /^apps\/desktop\/src-tauri\/src\/platform\//,
  /^packages\/ui\/src\/platform\//,
  /^apps\/extension\/src\/core\/platform\.ts$/,
  /(^|\/)(mac|win)\.(rs|mjs)$/,
];
/** 시험 코드와 들여온 코드, 앱 코드를 묶어 만든 사이트 파일. */
const EXEMPT = [/(^|\/)tests?(\/|\.rs$)/, /_tests\.rs$/, /\.test\.\w+$/, /^crates\/vt100\//, /(^|\/)vendor\//, /^apps\/site\/public\/assets\//];

const RUST = /\bcfg(?:!|_attr)?\s*\([^\]]*?(?:(?<![\"\w])(?:windows|unix)\b|\btarget_(?:os|family)\b)/;
const SCRIPT = /\bprocess\.platform\b|\bnavigator\??\.platform\b|\bos\.platform\(/;
/** `mac` · `win` 파일을 고르는 줄. 나눈 모듈의 `mod.rs`에는 이것만 있다. */
const PICK = /(?:#\[cfg(?:_attr)?\([^\]]*\)\]\s*)+(?:pub(?:\([^)]*\))?\s+)?(?:mod (?:mac|win|imp);|use (?:mac|win)\b[^;]*;)/g;
/** Rust 파일 끝의 시험 모듈. */
const RUST_TESTS = /#\[cfg\(test\)\]\s*mod \w+ \{[\s\S]*$/;
const RUST_COMMENTS = /^\s*\/\/.*$/gm;

/** 이 파일에 정한 자리 밖의 조건이 있는가. */
export function asksOs(path, text) {
  if ([...PLACES, ...EXEMPT].some((p) => p.test(path))) return false;
  if (path.endsWith('.rs')) return RUST.test(text.replace(RUST_TESTS, '').replace(RUST_COMMENTS, '').replace(PICK, ''));
  return /\.(ts|tsx|mts|cts|js|mjs|cjs)$/.test(path) && SCRIPT.test(text);
}

describe('운영체제 경계', () => {
  // 잡는 결함: 공통 코드에 운영체제 조건이 다시 생겨, 한 운영체제에서만 고친 동작이 흩어진다.
  it('정한 자리 밖에서 운영체제를 묻지 않는다', () => {
    const files = execFileSync('git', ['ls-files', '-co', '--exclude-standard'], { cwd: repo, encoding: 'utf8', maxBuffer: 1 << 26 });
    const found = files
      .split('\n')
      .filter((f) => f && existsSync(resolve(repo, f)) && asksOs(f, readFileSync(resolve(repo, f), 'utf8')))
      .sort();
    const allow = JSON.parse(readFileSync(resolve(repo, 'scripts/osBoundary.allow.json'), 'utf8'));
    assert.deepEqual(found, Object.values(allow).flat().sort());
  });

  // 잡는 결함: 찾는 글이 틀려 조건이 있어도 지나친다. 나눈 모듈의 고르는 줄이나 시험 코드까지 걸어 경계를 지킨 코드가 막힌다.
  it('조건을 찾아내고 허용한 모양은 지나친다', () => {
    for (const [path, text] of [
      ['crates/core/src/a.rs', '#[cfg(target_os = "macos")]\nfn f() {}'],
      ['crates/core/src/a.rs', 'if cfg!(windows) { 1 } else { 2 }'],
      ['crates/core/src/a.rs', '#[cfg(any(\n    unix,\n))]\nuse x::y;'],
      ['apps/desktop/src/a.tsx', "const mac = navigator.platform.startsWith('Mac');"],
      ['apps/extension/src/a.ts', "if (process.platform === 'win32') {}"],
    ]) {
      assert.equal(asksOs(path, text), true, text);
    }
    for (const [path, text] of [
      ['crates/core/src/a/mod.rs', '#[cfg(windows)]\nmod win;\n#[cfg(windows)]\nuse win as imp;'],
      ['crates/core/src/a/mod.rs', '#[cfg_attr(windows, path = "win.rs")]\n#[cfg_attr(not(windows), path = "mac.rs")]\nmod imp;'],
      ['crates/core/src/a.rs', 'fn f() {}\n\n#[cfg(test)]\nmod tests {\n    #[cfg(unix)]\n    fn t() {}\n}'],
      ['crates/core/src/a/win.rs', '#[cfg(windows)]\nfn f() {}'],
    ]) {
      assert.equal(asksOs(path, text), false, text);
    }
  });
});
