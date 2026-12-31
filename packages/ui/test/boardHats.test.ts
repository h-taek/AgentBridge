import { describe, it } from 'node:test';
// 0.10.0 — 보드 캐릭터의 세션 모자(docs/spec/02_requirements.md 2.7절). 같은 하니스의
// 세션끼리 모자로 가르므로, 같은 세션은 늘 같은 모자이고 세션이 다르면 대개 다른 모자다.
import { strict as assert } from 'node:assert';
import { hatFor } from '../src/board/boardHats.ts';

describe('boardSprites — 세션 모자', () => {
  it('같은 세션 id는 늘 같은 모자다', () => {
    const id = 'a677357f-5bcc-4ca8-9151-cc377e57788f';
    assert.deepEqual(hatFor(id), hatFor(id));
  });

  it('세션이 여럿이면 모양과 색이 고루 나온다', () => {
    const hats = Array.from({ length: 40 }, (_, i) => hatFor(`session-${i}-${i * 7919}`));
    assert.equal(new Set(hats.map((h) => h.shape)).size, 4);
    assert.ok(new Set(hats.map((h) => h.color)).size >= 5);
    assert.ok(new Set(hats.map((h) => `${h.shape}/${h.color}`)).size >= 15);
  });
});
