// 세션 탭을 닫을 때 확인 창을 띄울지 (spec/02 2.2절, spec/03 7.4절).
//
// 판정만 여기 둔다. 묻는 자리와 확인 문구는 chatPanel에 있다.
import type { SessionClosePlanResult } from '@agentbridge/ui/protocol';

export type CloseDecision = 'close' | 'ask';

export interface CloseState {
  // IDE나 창이 내려가는 중. 되돌릴 자리가 없다.
  shuttingDown: boolean;
  // 세션이 삭제·정리됐다(session.removed).
  removed: boolean;
  // 하니스 프로세스가 돈다(session.exit을 받으면 거짓).
  running: boolean;
  // 사용자가 설정(`agentbridge.session.confirmClose`)에서 확인을 껐다.
  askDisabled: boolean;
}

/** 거짓이면 core에 묻지 않고 닫는다. */
export function closeNeedsPlan(s: CloseState): boolean {
  return !s.shuttingDown && !s.removed && s.running && !s.askDisabled;
}

/**
 * `plan`은 session.closePlan 답. 묻지 못했거나 실패했으면 null — 판정할 수 없으면 묻지 않는다.
 * `working`은 core가 매긴 '진행 중'이다(60초 넘게 출력이 없는 '모름'은 들지 않는다).
 */
export function decideClose(s: CloseState, plan: SessionClosePlanResult | null): CloseDecision {
  if (!closeNeedsPlan(s) || !plan) return 'close';
  if (!plan.working || plan.otherViewers > 0) return 'close';
  return 'ask';
}
