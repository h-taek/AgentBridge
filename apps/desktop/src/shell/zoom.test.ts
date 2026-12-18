import { describe, expect, it } from 'vitest';
import { clampZoom, nextZoom } from './zoom';

describe('화면 배율 단계', () => {
  // 잡는 결함: 단계 사이 값(옛 저장값)에서 한 단계를 건너뛰거나 제자리에 머물고, 끝 단계에서 범위를 넘는다.
  it('moves to the nearest step in the pressed direction and stops at the ends', () => {
    expect(nextZoom(1, 1)).toBe(1.1);
    expect(nextZoom(1, -1)).toBe(0.9);
    expect(nextZoom(1.05, 1)).toBe(1.1);
    expect(nextZoom(1.05, -1)).toBe(1);
    expect(nextZoom(2, 1)).toBe(2);
    expect(nextZoom(0.5, -1)).toBe(0.5);
  });

  // 잡는 결함: 손으로 고친 설정 파일의 엉뚱한 값이 화면을 못 쓸 만큼 키우거나 줄인다.
  it('clamps a stored value into the step range', () => {
    expect(clampZoom('2')).toBe(0.9);
    expect(clampZoom(Number.NaN)).toBe(0.9);
    expect(clampZoom(9)).toBe(2);
    expect(clampZoom(0.1)).toBe(0.5);
  });
});
