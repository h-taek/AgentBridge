// Merge Pull Request를 끄는 조건과 이유(spec/02 6.7절 •3.3). 닫혔거나 이미 합쳐졌거나 초안이거나, 검사가 실패했거나 충돌이 있으면 끈다.
// 검사 결과를 해석하지 못했을 때(`unreadable`)도 끈다 — 실패를 가렸을 수 있다.
// 검사가 아직 도는 중이거나 충돌 여부를 GitHub가 아직 계산하지 못한 경우(unknown)는 끄지 않는다 — GitHub가 병합 때 판단한다.
import type { PrDetail } from '../../panels/github/api';

/** 병합을 막는 이유의 문구 키(`pr.` 이름공간 안). 막지 않으면 null. */
export function mergeBlock(d: Pick<PrDetail, 'state' | 'draft' | 'checks' | 'mergeable'>): string | null {
  if (d.state === 'merged') return 'merge.merged';
  if (d.state === 'closed') return 'merge.closed';
  if (d.draft) return 'merge.draft';
  if (d.checks === 'failed') return 'merge.checksFailed';
  if (d.checks === 'unreadable') return 'merge.checksUnreadable';
  if (d.mergeable === 'conflicting') return 'merge.conflict';
  return null;
}
