// 떠 있는 세션·터미널 탭 몸체(탭 id → 컨트롤러). 닫기 확인·창 닫기 줄·끌어 놓기·core 이벤트가 탭을 찾는 자리다.
import type { SessionController } from './controller';

export interface LiveTab {
  tabId: string;
  kind: 'session' | 'terminal';
  ctl: SessionController;
  /** Finder에서 Shift로 놓은 파일을 입력에 넣는다(세션 탭은 core 첨부로 복사한 경로). 넣지 못한 것이 있으면 그 안내를 돌려준다. */
  dropFiles(paths: string[], dirs: boolean[]): Promise<string | null>;
  /** 앱 안(파일 트리)에서 끌어 온 경로를 그대로 입력에 넣고 그 탭에 초점을 준다. 첨부로 복사하지 않는다. */
  insertPaths(paths: string[]): void;
}

export const live = new Map<string, LiveTab>();

export function liveBySession(sessionId: string): LiveTab | undefined {
  for (const t of live.values()) if (t.ctl.sessionId === sessionId) return t;
  return undefined;
}

/** session.openTab으로 생겨 보이지 않아도 바로 붙을 세션(몸체가 뜰 때 꺼내 간다, 계획 4.2절). */
export const attachNow = new Set<string>();
