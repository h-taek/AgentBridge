import { findSessionTab, state } from '../../../state/store';

/** 띠와 승인 상자에 보일 세션 이름: 세션 제목, 없으면(셸 세션 등) 그 세션 탭의 제목, 그것도 없으면 id 앞 8자. */
export function sessionLabel(sessionId: string): string {
  const session = Object.values(state.sessions).flat().find((s) => s.sessionId === sessionId);
  return session?.title || findSessionTab(sessionId)?.tab.title || sessionId.slice(0, 8);
}
