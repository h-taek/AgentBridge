// 메시지 규약 호환 검사(spec/03 2.2절). 발행 때 남긴 core 버전의 메시지 타입(protocol-released/<버전>/)과
// 지금 타입(src/protocol/)을 TypeScript 할당 검사로 대조한다.
//   - 옛 명령 · 알림이 지금도 있다(옛 화면이 부르고 기다린다).
//   - 화면이 보내는 요청: 옛 params가 지금 params에 들어간다(새 core가 옛 화면의 요청을 받는다).
//   - core가 보내는 답 · 알림: 지금 형식이 옛 형식에 들어간다(옛 화면이 기대한 칸을 같은 형식으로 갖는다).
//   - 문자열 · 숫자 값 목록은 넓혀 비교한다 — 값을 더하는 것은 호환이다(화면은 모르는 값을 기본 모양으로 그린다).
import { execFileSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

/** 규약 폴더의 세대(`PROTOCOL`), 명령 이름, 알림 이름. */
export function readProtocol(dir) {
  const methods = readFileSync(join(dir, 'methods.ts'), 'utf8');
  const event = readFileSync(join(dir, 'Event.ts'), 'utf8');
  return {
    generation: Number(methods.match(/export const PROTOCOL = (\d+);/)?.[1]),
    methods: [...methods.matchAll(/^\s*"([^"]+)": \{ params:/gm)].map((m) => m[1]),
    events: [...event.matchAll(/"method": "([^"]+)"/g)].map((m) => m[1]),
  };
}

/** 검사 파일 본문. 줄 끝 주석이 그 줄의 대상이라 tsc 오류 줄에서 어느 명령 · 알림인지 읽는다. */
export function compatSource(oldDir, newDir, names) {
  const lines = [
    `import type { RequestMap as OM } from ${JSON.stringify(join(oldDir, 'methods'))};`,
    `import type { Event as OE } from ${JSON.stringify(join(oldDir, 'Event'))};`,
    `import type { RequestMap as NM } from ${JSON.stringify(join(newDir, 'methods'))};`,
    `import type { Event as NE } from ${JSON.stringify(join(newDir, 'Event'))};`,
    'type W<T> = T extends string ? string : T extends number ? number : T extends boolean ? boolean : T extends null | undefined ? T : T extends readonly (infer U)[] ? W<U>[] : { [K in keyof T]: W<T[K]> };',
    'type Fits<A, B> = [W<A>] extends [W<B>] ? true : false;',
  ];
  let n = 0;
  for (const m of names.methods) {
    const k = JSON.stringify(m);
    lines.push(`export const c${n++}: Fits<OM[${k}]["params"], NM[${k}]["params"]> = true; // 요청 ${m}`);
    lines.push(`export const c${n++}: Fits<NM[${k}]["result"], OM[${k}]["result"]> = true; // 답 ${m}`);
  }
  for (const e of names.events) {
    const k = JSON.stringify(e);
    lines.push(`export const c${n++}: Fits<Extract<NE, { method: ${k} }>, Extract<OE, { method: ${k} }>> = true; // 알림 ${e}`);
  }
  return lines.join('\n') + '\n';
}

/** 옛 폴더와 지금 폴더를 대조해 문제 목록을 낸다. 비었으면 호환이다. */
export function checkCompat(oldDir, newDir, tsc) {
  const before = readProtocol(oldDir);
  const now = readProtocol(newDir);
  const problems = [
    ...before.methods.filter((m) => !now.methods.includes(m)).map((m) => `명령 ${m}이 없어졌다`),
    ...before.events.filter((e) => !now.events.includes(e)).map((e) => `알림 ${e}이 없어졌다`),
  ];
  const names = {
    methods: before.methods.filter((m) => now.methods.includes(m)),
    events: before.events.filter((e) => now.events.includes(e)),
  };
  const work = mkdtempSync(join(tmpdir(), 'ab-compat-'));
  try {
    const check = join(work, 'compat.ts');
    writeFileSync(check, compatSource(oldDir, newDir, names));
    try {
      execFileSync(
        process.execPath,
        [tsc, '--noEmit', '--strict', '--target', 'es2022', '--module', 'esnext', '--moduleResolution', 'bundler', '--skipLibCheck', check],
        { stdio: 'pipe', encoding: 'utf8' },
      );
    } catch (e) {
      const out = `${e.stdout || ''}${e.stderr || ''}`;
      const source = readFileSync(check, 'utf8').split('\n');
      const named = [...out.matchAll(/compat\.ts\((\d+),\d+\): error/g)].map(
        (m) => `${source[Number(m[1]) - 1]?.split('// ')[1] ?? '?'}이 옛 형식과 맞지 않는다`,
      );
      problems.push(...(named.length > 0 ? named : [`tsc 실패:\n${out}`]));
    }
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  return problems;
}

/** 남긴 버전 폴더 중 지금과 같은 세대만(세대를 올리면 그 전 세대는 뺀다). */
export function releasedDirs(releasedRoot, generation) {
  if (!existsSync(releasedRoot)) return [];
  return readdirSync(releasedRoot, { withFileTypes: true })
    .filter((d) => d.isDirectory())
    .map((d) => join(releasedRoot, d.name))
    .filter((dir) => readProtocol(dir).generation === generation)
    .sort();
}

/** 지금 타입을 남긴다. 이미 있으면 덮지 않는다. */
export function release(protocolDir, releasedRoot, version) {
  const dest = join(releasedRoot, version);
  if (existsSync(dest)) throw new Error(`이미 남긴 버전이다: ${dest}`);
  mkdirSync(releasedRoot, { recursive: true });
  cpSync(protocolDir, dest, { recursive: true });
  return dest;
}
