// 오른쪽 패널 머리 배지의 수 모양. Git · GitHub가 함께 쓴다.

/** 1000부터 천 단위를 버려 '1K'처럼 쓴다(spec/02 6.1절). */
export function badgeCount(n: number): string {
  return n < 1000 ? String(n) : `${Math.floor(n / 1000)}K`;
}
