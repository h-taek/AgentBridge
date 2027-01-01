#!/usr/bin/env node
// Rust가 실제로 보내는 줄과 생성된 TS 타입(packages/ui/src/protocol)이 맞는지 검사한다.
//
// 1. 새 견본: 실행마다 `cargo test -p ergane-core --test protocol serialization_samples`를
//    ERGANE_SAMPLES_OUT=<임시 폴더>로 돌려, 실제 송신 경로(codec::encode_event·encode_reply·encode_request)로
//    만든 줄을 받는다.
// 2. 저장소 견본(crates/core/tests/protocol_samples)과 대조한다. 다르면 실패. `--update`를 주면 저장소 견본을 새 견본으로
//    바꾼다(이때만 저장소를 쓴다).
// 3. 봉투 검사: jsonrpc가 "2.0"이고, 이벤트는 id 없이 method, 답은 id와 result, 오류는 id와 정수 error.code가 있다.
// 4. 값 검사: 견본이 적은 경로마다 정수 칸은 정수, 생략 칸은 부모 객체가 있고 키가 없음, null 칸은 null.
// 5. 타입 검사: 견본마다 `const s: <타입> = <값>;`을 tsc(strict)로 돌린다.
// 6. 호환 검사: 발행 때 남긴 같은 세대의 타입(packages/ui/protocol-released/<core 버전>/)마다 지금 타입이 옛 화면을
//    깨지 않는지 본다(spec/03 2.2절, packages/ui/scripts/protocolCompat.mjs).
//
// `--release`를 주면 검사를 모두 통과한 뒤 지금 타입을 protocol-released/<Cargo.toml의 core 버전>/에 남긴다. 발행 때 한 번 쓴다.
//
// tsc는 저장소 루트의 개발 의존을 쓴다.
import { execFileSync } from 'node:child_process';
import { cpSync, existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { checkCompat, readProtocol, release, releasedDirs } from '../packages/ui/scripts/protocolCompat.mjs';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
const repoSamplesDir = join(repo, 'crates/core/tests/protocol_samples');
const protocolDir = join(repo, 'packages/ui/src/protocol');
const tsc = join(repo, 'node_modules/typescript/bin/tsc');
const releasedRoot = join(repo, 'packages/ui/protocol-released');
const update = process.argv.includes('--update');
const releasing = process.argv.includes('--release');

function coreVersion() {
  const toml = readFileSync(join(repo, 'Cargo.toml'), 'utf8');
  const section = toml.split(/^\[/m).find((s) => s.startsWith('workspace.package]'));
  const v = section?.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
  if (!v) throw new Error('Cargo.toml [workspace.package]에 version이 없다');
  return v;
}

if (!existsSync(tsc)) {
  console.error(`tsc가 없다: ${tsc} (저장소 루트에서 pnpm install을 먼저 한다)`);
  process.exit(1);
}

const problems = [];
const work = mkdtempSync(join(tmpdir(), 'ab-protocol-'));
try {
  // ─── 1. 새 견본 ───
  const freshDir = join(work, 'samples');
  try {
    execFileSync('cargo', ['test', '-q', '-p', 'ergane-core', '--test', 'protocol', 'serialization_samples'], {
      cwd: repo,
      env: { ...process.env, ERGANE_SAMPLES_OUT: freshDir },
      stdio: 'pipe',
      encoding: 'utf8',
    });
  } catch (e) {
    console.error(`견본을 만들지 못했다:\n${e.stdout || ''}${e.stderr || ''}`);
    process.exit(1);
  }
  const listJson = (dir) => (existsSync(dir) ? readdirSync(dir).filter((f) => f.endsWith('.json')).sort() : []);
  const files = listJson(freshDir);
  if (files.length === 0) {
    console.error(`새 견본이 없다: ${freshDir}`);
    process.exit(1);
  }

  // ─── 2. 저장소 견본과 대조 ───
  if (update) {
    rmSync(repoSamplesDir, { recursive: true, force: true });
    cpSync(freshDir, repoSamplesDir, { recursive: true });
    console.log(`check-protocol: 저장소 견본 ${files.length}개를 다시 썼다`);
  } else {
    const committed = listJson(repoSamplesDir);
    for (const f of new Set([...files, ...committed])) {
      const a = files.includes(f) ? readFileSync(join(freshDir, f), 'utf8') : null;
      const b = committed.includes(f) ? readFileSync(join(repoSamplesDir, f), 'utf8') : null;
      if (a !== b) problems.push(`${f}: 저장소 견본이 Rust 송신 결과와 다르다 (--update로 다시 쓴다)`);
    }
  }

  const samples = files.map((f) => ({ file: f, ...JSON.parse(readFileSync(join(freshDir, f), 'utf8')) }));

  // ─── 3. 봉투 ───
  const has = (o, k) => o !== null && typeof o === 'object' && !Array.isArray(o) && Object.prototype.hasOwnProperty.call(o, k);
  const payloadOf = (s) => {
    const line = s.line;
    if (!has(line, 'jsonrpc') || line.jsonrpc !== '2.0') problems.push(`${s.file}: jsonrpc가 "2.0"이 아니다`);
    switch (s.kind) {
      case 'event': {
        if (has(line, 'id')) problems.push(`${s.file}: 이벤트에 id가 있다`);
        if (typeof line.method !== 'string') problems.push(`${s.file}: 이벤트에 method가 없다`);
        const { jsonrpc: _j, ...rest } = line;
        return rest;
      }
      case 'reply':
        if (!has(line, 'id') || !has(line, 'result') || has(line, 'error')) problems.push(`${s.file}: 답 봉투가 틀렸다`);
        return line.result;
      case 'error':
        if (!has(line, 'id') || !has(line, 'error') || has(line, 'result')) problems.push(`${s.file}: 오류 봉투가 틀렸다`);
        else if (!Number.isInteger(line.error.code)) problems.push(`${s.file}: error.code가 정수가 아니다`);
        return line.error;
      case 'request':
        if (!has(line, 'id') || typeof line.method !== 'string' || !has(line, 'params')) problems.push(`${s.file}: 요청 봉투가 틀렸다`);
        return line.params;
      default:
        problems.push(`${s.file}: 모르는 견본 종류 ${s.kind}`);
        return undefined;
    }
  };
  for (const s of samples) s.payload = payloadOf(s);

  // ─── 4. 값 ───
  function at(value, path) {
    let cur = value;
    for (const key of path) {
      if (cur === null || typeof cur !== 'object' || !Object.prototype.hasOwnProperty.call(cur, key)) return { found: false };
      cur = cur[key];
    }
    return { found: true, value: cur };
  }
  for (const s of samples) {
    for (const p of s.integers ?? []) {
      const r = at(s.payload, p);
      if (!r.found || !Number.isInteger(r.value)) problems.push(`${s.file}: ${p.join('.')}가 정수가 아니다`);
    }
    for (const p of s.absent ?? []) {
      const parent = at(s.payload, p.slice(0, -1));
      if (!parent.found || parent.value === null || typeof parent.value !== 'object' || Array.isArray(parent.value)) {
        problems.push(`${s.file}: ${p.join('.')}의 부모 객체가 없다`);
      } else if (has(parent.value, p[p.length - 1])) {
        problems.push(`${s.file}: ${p.join('.')}가 생략되지 않았다`);
      }
    }
    for (const p of s.nulls ?? []) {
      const r = at(s.payload, p);
      if (!r.found || r.value !== null) problems.push(`${s.file}: ${p.join('.')}가 null이 아니다`);
    }
  }

  // ─── 5. 타입 ───
  const lines = [`import type * as P from ${JSON.stringify(join(protocolDir, 'index'))};`, ''];
  samples.forEach((s, i) => {
    lines.push(`// ${s.file}`);
    lines.push(`export const s${i}: ${s.type} = ${JSON.stringify(s.payload, null, 2)};`);
  });
  const check = join(work, 'check.ts');
  writeFileSync(check, lines.join('\n') + '\n');
  try {
    execFileSync(
      process.execPath,
      [tsc, '--noEmit', '--strict', '--target', 'es2022', '--module', 'esnext', '--moduleResolution', 'bundler', '--skipLibCheck', check],
      { stdio: 'pipe', encoding: 'utf8' },
    );
  } catch (e) {
    problems.push(`tsc 실패:\n${e.stdout || ''}${e.stderr || ''}`);
  }

  // ─── 6. 호환 ───
  const released = releasedDirs(releasedRoot, readProtocol(protocolDir).generation);
  for (const dir of released) {
    for (const p of checkCompat(dir, protocolDir, tsc)) problems.push(`${dir.slice(releasedRoot.length + 1)} 대비: ${p}`);
  }

  if (problems.length > 0) {
    console.error(problems.join('\n'));
    console.error(`check-protocol: 견본 ${samples.length}개 중 문제 ${problems.length}건`);
    process.exit(1);
  }
  console.log(`check-protocol: 견본 ${samples.length}개 · 남긴 버전 ${released.length}개 대비 통과`);
  if (releasing) console.log(`check-protocol: 지금 타입을 남겼다: ${release(protocolDir, releasedRoot, coreVersion())}`);
} finally {
  rmSync(work, { recursive: true, force: true });
}
