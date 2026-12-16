import { describe, it } from 'node:test';
import { strict as assert } from 'node:assert';
import { readFileSync, existsSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const out = resolve(fileURLToPath(new URL('..', import.meta.url)), 'dist/picker.js');
const src = () => readFileSync(out, 'utf8');

describe('viewerPicker 산출물', () => {
  it('빌드가 파일을 낸다', () => {
    assert.ok(existsSync(out), 'pnpm --filter @agentbridge/ui build를 먼저 돌린다');
  });

  it('문법 오류 없이 파싱된다', () => {
    assert.doesNotThrow(() => new Function(readFileSync(out, 'utf8')));
  });

  it('한 덩어리로 감싸여 전역 이름을 만들지 않는다', () => {
    // esbuild가 앞에 붙이는 strict 지시문 하나만 걷어내면 나머지는 IIFE 한 덩어리여야 한다.
    const src = readFileSync(out, 'utf8').trim().replace(/^["']use strict["'];?\s*/, '');
    assert.match(src, /^\(/);
  });

  it('출처가 다른 메시지를 버린다', () => {
    assert.match(readFileSync(out, 'utf8'), /\.origin !== \w+/);
  });

  it('부모(뷰어 웹뷰) 창이 보낸 메시지만 받는다 — 페이지 안의 다른 프레임은 걸러진다', () => {
    assert.match(readFileSync(out, 'utf8'), /\.source !== parent/);
  });

  it('mode 값과 scroll 좌표는 형태를 검사한 것만 받는다', () => {
    assert.match(src(), /\.mode !== "agent" && \w+\.mode !== "read"/);
    assert.match(src(), /typeof \w+\.y != ?"number"|typeof \w+\.y !== "number"/);
  });

  it('밖으로 보낼 때 targetOrigin을 준다', () => {
    assert.match(readFileSync(out, 'utf8'), /parent\.postMessage\(\w+, \w+\)/);
  });

  it('뜰 때 자기 경로를 싣는다', () => assert.match(src(), /ab: "ready", url: location\.pathname \+ location\.hash/));
  it('창 전체 기록을 거스르지 않는다', () =>
    assert.doesNotMatch(src(), /history\.(back|forward|go)\(|navigation\.(back|forward|traverseTo)\(/));
});
