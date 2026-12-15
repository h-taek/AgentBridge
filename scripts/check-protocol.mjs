#!/usr/bin/env node
// Rust 시험이 내보낸 직렬화 견본(crates/core/tests/protocol_samples/*.json)을 생성된 TS 타입
// (packages/ui/src/protocol)으로 검사한다.
//
// 1. 타입 검사: 견본마다 `const s: <타입> = <값>;`을 적은 파일을 tsc(strict)로 돌린다. 칸 이름·모양이
//    TS 타입과 다르면(없는 칸, 모르는 칸, 다른 값) 실패한다.
// 2. 값 검사: 견본이 적은 경로마다 정수 칸은 number, 선택 칸은 생략(키 없음), null 칸은 null인지 본다.
//
// 견본은 `cargo test -p agentbridge-core --test protocol`이 만든다. tsc는 저장소 루트의 개발 의존을 쓴다.
import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
const samplesDir = join(repo, 'crates/core/tests/protocol_samples');
const protocolDir = join(repo, 'packages/ui/src/protocol');
const tsc = join(repo, 'node_modules/.bin/tsc');

const problems = [];
if (!existsSync(tsc)) {
  console.error(`tsc가 없다: ${tsc} (저장소 루트에서 pnpm install을 먼저 한다)`);
  process.exit(1);
}
const files = readdirSync(samplesDir).filter((f) => f.endsWith('.json')).sort();
if (files.length === 0) {
  console.error(`견본이 없다: ${samplesDir}`);
  process.exit(1);
}
const samples = files.map((f) => ({ file: f, ...JSON.parse(readFileSync(join(samplesDir, f), 'utf8')) }));

// ─── 값 검사 ───
function at(value, path) {
  let cur = value;
  for (const key of path) {
    if (cur === null || typeof cur !== 'object' || !Object.prototype.hasOwnProperty.call(cur, key)) {
      return { found: false };
    }
    cur = cur[key];
  }
  return { found: true, value: cur };
}
for (const s of samples) {
  for (const p of s.numbers ?? []) {
    const r = at(s.value, p);
    if (!r.found || typeof r.value !== 'number') problems.push(`${s.file}: ${p.join('.')}가 number가 아니다`);
  }
  for (const p of s.absent ?? []) {
    if (at(s.value, p).found) problems.push(`${s.file}: ${p.join('.')}가 생략되지 않았다`);
  }
  for (const p of s.nulls ?? []) {
    const r = at(s.value, p);
    if (!r.found || r.value !== null) problems.push(`${s.file}: ${p.join('.')}가 null이 아니다`);
  }
}

// ─── 타입 검사 ───
const work = mkdtempSync(join(tmpdir(), 'ab-protocol-'));
try {
  const lines = [`import type * as P from ${JSON.stringify(join(protocolDir, 'index'))};`, ''];
  samples.forEach((s, i) => {
    lines.push(`// ${s.file}`);
    lines.push(`export const s${i}: ${s.type} = ${JSON.stringify(s.value, null, 2)};`);
  });
  const check = join(work, 'check.ts');
  writeFileSync(check, lines.join('\n') + '\n');
  try {
    execFileSync(
      tsc,
      ['--noEmit', '--strict', '--target', 'es2022', '--module', 'esnext', '--moduleResolution', 'bundler', '--skipLibCheck', check],
      { stdio: 'pipe', encoding: 'utf8' },
    );
  } catch (e) {
    problems.push(`tsc 실패:\n${e.stdout || ''}${e.stderr || ''}`);
  }
} finally {
  rmSync(work, { recursive: true, force: true });
}

if (problems.length > 0) {
  console.error(problems.join('\n'));
  console.error(`check-protocol: 견본 ${samples.length}개 중 문제 ${problems.length}건`);
  process.exit(1);
}
console.log(`check-protocol: 견본 ${samples.length}개 통과`);
