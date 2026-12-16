import { describe, it } from 'node:test';
import { strict as assert } from 'node:assert';
import { drawSprite, type SpriteHarness, type SpriteState } from '../src/board/boardSprites.ts';
import { hatFor } from '../src/board/boardHats.ts';

const PAL = { run: '#00f', wait: '#f00', done: '#0f0', quiet: '#ff0', idle: '#888' };

// 칠한 색만 모으는 가짜 캔버스.
function colorsOf(harness: SpriteHarness, state: SpriteState, hat = hatFor('s')): Set<string> {
  const used = new Set<string>();
  const ctx = {
    fillStyle: '',
    globalAlpha: 1,
    clearRect() {},
    fillRect() {
      used.add(String(this.fillStyle).toLowerCase());
    },
  };
  drawSprite(ctx, harness, state, 0, PAL, hat);
  return used;
}

const isGrey = (c: string): boolean => /^#([0-9a-f]{2})\1\1$/.test(c);

describe('boardSprites — 닫힌 카드 색', () => {
  it('claude: 몸은 회색, 눈은 그대로', () => {
    const open = colorsOf('claude', 'idle');
    const closed = colorsOf('claude', 'closed');
    assert.ok(open.has('#d97757'));
    assert.ok(!closed.has('#d97757'));
    assert.ok(closed.has('#1b1b22'));
  });

  it('codex: 몸통만 회색, 화면과 얼굴은 그대로', () => {
    const closed = colorsOf('codex', 'closed');
    assert.ok(!closed.has('#5a7bff') && !closed.has('#3c55c9'));
    assert.ok(closed.has('#1a2147'));
    assert.ok(closed.has('#7ff3ff'));
  });

  it('agy: 로고 테두리 네 색만 남고 나머지는 회색', () => {
    const hat = hatFor('s');
    const closed = colorsOf('agy', 'closed', hat);
    for (const c of ['#4f8bff', '#e8505b', '#f7b52b', '#3fbf6f']) assert.ok(closed.has(c), c);
    const rest = [...closed].filter(
      (c) => !['#4f8bff', '#e8505b', '#f7b52b', '#3fbf6f', hat.color, '#f4f4f4', 'transparent'].includes(c),
    );
    assert.ok(rest.length > 0);
    for (const c of rest) assert.ok(isGrey(c), c);
  });

  it('모자는 닫혀도 색을 둔다', () => {
    const hat = hatFor('s');
    for (const h of ['claude', 'codex', 'agy'] as const) assert.ok(colorsOf(h, 'closed', hat).has(hat.color), h);
  });
});
