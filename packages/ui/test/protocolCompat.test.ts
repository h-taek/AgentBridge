import { describe, it, before, after } from 'node:test';
import { strict as assert } from 'node:assert';
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { checkCompat } from '../scripts/protocolCompat.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const protocol = join(here, '../src/protocol');
const tsc = join(here, '../../../node_modules/typescript/bin/tsc');

/** 지금 타입을 복사하고 파일마다 [찾을 글, 바꿀 글]을 적용한다. 찾을 글이 없으면 시험 준비가 틀린 것이다. */
function variant(root: string, name: string, edits: Record<string, [string, string][]>): string {
  const dir = join(root, name);
  cpSync(protocol, dir, { recursive: true });
  for (const [file, pairs] of Object.entries(edits)) {
    let text = readFileSync(join(dir, file), 'utf8');
    for (const [from, to] of pairs) {
      assert.ok(text.includes(from), `${file}에 ${from}이 없다`);
      text = text.replace(from, to);
    }
    writeFileSync(join(dir, file), text);
  }
  return dir;
}

describe('protocol compatibility check', () => {
  let root: string;
  let old: string;
  before(() => {
    root = mkdtempSync(join(tmpdir(), 'ab-compat-test-'));
    old = variant(root, 'old', {});
  });
  after(() => rmSync(root, { recursive: true, force: true }));

  // 잡는 결함: 더하기만 한 변경(값 목록에 값 추가, 선택 칸 추가, 답에 칸 추가, 새 명령 · 알림)을 깨는 변경으로 막아,
  // 새 하니스 하나 더할 때마다 세대를 올리게 된다(spec/03 2.2절).
  it('passes additions: a new enum value, new fields, a new method and a new event', () => {
    const now = variant(root, 'added', {
      'Harness.ts': [['"agy"', '"agy" | "opencode"']],
      'HelloParams.ts': [['protocol: number,', 'protocol: number, extra?: string,']],
      'HelloResult.ts': [['runningSessions: number,', 'runningSessions: number, added: string,']],
      'methods.ts': [['  "core.ping": {', '  "x.new": { params: Empty; result: Empty };\n  "core.ping": {']],
      'Event.ts': [['export type Event = ', 'export type Event = { "method": "x.changed" } | ']],
    });
    assert.deepEqual(checkCompat(old, now, tsc), []);
  });

  // 잡는 결함: 옛 화면을 깨는 변경(명령 · 알림 삭제, 요청에 꼭 필요한 칸 추가, 답 칸의 형식 변경)을 통과시켜,
  // 같은 세대라고 붙은 옛 화면이 실패하거나 틀린 값을 읽는다.
  it('names each breaking change: removed method or event, a new required param, a changed reply field', () => {
    const now = variant(root, 'broken', {
      'HelloParams.ts': [['protocol: number,', 'protocol: number, extra: string,']],
      'HelloResult.ts': [['hostId?: string,', 'hostId?: number,']],
      'methods.ts': [['  "core.ping": { params: Empty; result: Empty };\n', '']],
      'Event.ts': [['| { "method": "session.reveal", "params": SessionRef } ', '']],
    });
    assert.deepEqual(checkCompat(old, now, tsc).sort(), [
      '답 hello이 옛 형식과 맞지 않는다',
      '명령 core.ping이 없어졌다',
      '알림 session.reveal이 없어졌다',
      '요청 hello이 옛 형식과 맞지 않는다',
    ]);
  });
});
