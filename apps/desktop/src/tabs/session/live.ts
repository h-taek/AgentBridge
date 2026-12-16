// 떠 있는 세션·터미널 탭 몸체(탭 id → 컨트롤러). 닫기 확인·창 닫기 줄·끌어 놓기·core 이벤트가 탭을 찾는 자리다.
import type { SessionController } from './controller';

export interface LiveTab {
  tabId: string;
  kind: 'session' | 'terminal';
  ctl: SessionController;
  /** 끌어 놓은 경로를 입력에 넣는다. */
  dropPaths(batch: number, paths: string[]): Promise<void>;
}

export const live = new Map<string, LiveTab>();

export function liveBySession(sessionId: string): LiveTab | undefined {
  for (const t of live.values()) if (t.ctl.sessionId === sessionId) return t;
  return undefined;
}

/** session.openTab으로 생겨 보이지 않아도 바로 붙을 세션(몸체가 뜰 때 꺼내 간다, 계획 4.2절). */
export const attachNow = new Set<string>();
