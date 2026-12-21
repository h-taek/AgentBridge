// 모니터 카드 칸 배치(layout.ts). 기대 자리는 손으로 구했다.
import { describe, expect, it } from 'vitest';
import type { MonitorItem } from '@agentbridge/ui/protocol';
import { arrange, type Tile } from './layout';

const text = (key: string): MonitorItem => ({ key, title: key, updatedAt: '', kind: 'text', text: 'x' });
const progress = (key: string): MonitorItem => ({ key, title: key, updatedAt: '', kind: 'progress', value: 1, max: 2 });

const overlaps = (a: Tile, b: Tile) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
const noOverlap = (tiles: Record<string, Tile>) => {
  const all = Object.values(tiles);
  return all.every((a, i) => all.every((b, j) => i === j || !overlaps(a, b)));
};

describe('monitor tile layout', () => {
  // 잡는 결함: 새 core가 더한 카드 종류의 크기를 찾지 못해 판 배치가 통째로 깨진다(spec/03 2.2절 — 모르는 값은 기본 모양).
  it('places a card of an unknown kind like a text card', () => {
    const unknown = { key: 'u', title: 'u', updatedAt: '', kind: 'table' } as unknown as MonitorItem;
    expect(arrange([unknown], {}, 6).u).toEqual(arrange([text('u')], {}, 6).u);
  });

  // 잡는 결함: 끌어 놓은 카드가 다른 카드 위에 겹쳐 놓이거나, 놓은 자리로 가지 않거나, 비켜난 카드가 판 밖으로 나간다.
  it('puts a dropped card where it was dropped and moves the covered card to a free cell', () => {
    const items = [text('a'), text('b')];
    const saved = { a: { x: 0, y: 0, w: 3, h: 2 }, b: { x: 3, y: 0, w: 3, h: 2 } };
    const out = arrange(items, saved, 6, { key: 'b', tile: { x: 0, y: 0, w: 3, h: 2 } });
    expect(out.b).toEqual({ x: 0, y: 0, w: 3, h: 2 });
    expect(out.a).toEqual({ x: 3, y: 0, w: 3, h: 2 });
    expect(noOverlap(out)).toBe(true);
  });

  // 잡는 결함: 기억한 배치가 지금 열 수보다 넓으면 카드가 판 오른쪽 밖으로 나가거나 서로 겹친다.
  it('fits a remembered layout into a narrower board without overlap', () => {
    const items = [progress('a'), text('b')];
    const saved = { a: { x: 0, y: 0, w: 4, h: 2 }, b: { x: 4, y: 0, w: 3, h: 2 } };
    const out = arrange(items, saved, 3);
    expect(out.a).toEqual({ x: 0, y: 0, w: 3, h: 2 });
    expect(out.b).toEqual({ x: 0, y: 2, w: 3, h: 2 });
  });

  // 잡는 결함: 새 카드가 빈 칸을 두고 맨 아래에 붙는다.
  it('fills the first free gap with a new card', () => {
    const items = [text('a'), text('b'), text('n')];
    const saved = { a: { x: 0, y: 0, w: 3, h: 2 }, b: { x: 0, y: 2, w: 6, h: 2 } };
    expect(arrange(items, saved, 6).n).toEqual({ x: 3, y: 0, w: 3, h: 2 });
  });

  // 잡는 결함: 크기 손잡이로 종류의 최소보다 작게 줄여 차트가 찌그러진다.
  it('keeps a resized card at least its kind minimum', () => {
    const out = arrange([progress('a')], {}, 6, { key: 'a', tile: { x: 0, y: 0, w: 1, h: 1 } });
    expect(out.a).toEqual({ x: 0, y: 0, w: 2, h: 2 });
  });
});
