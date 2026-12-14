// CaptureManager facade — 2026-06-07 M2-5: 턴 기록을 PTY 스크래핑 → transcript 읽기로 전환(설계 §E).
// chatPanel은 세션을 매니저에 등록만 하고, 매니저가 종료 훅 신호를 받아 그 신호가 실어 온
// transcript를 읽어 turns.jsonl을 쌓는다(0.5.0 A-2). 표시는 PTY 유지.

import { CaptureManager, type TurnsAssistantDetail } from '@agentbridge/core';
import type { CliKind } from '../../shared/types';
import * as workspaceStore from '../workspaceStore';
import { getCompactionScheduler, getWorkspaceStore, getLogger } from '../coreInstances';
import { getConfig } from '../../settings/config';
import { setHookDisabled } from '../hookStatusStore';
import { syncTitleFromHarness } from '../sessionNaming';

// logger는 호출 시점에 lazily 조회 (모듈 로드 시 coreInstances 미초기화 가능).
const manager = new CaptureManager({
  logger: {
    log: (m) => getLogger().log(m),
    warn: (m) => getLogger().warn(m),
  },
  // 신호가 왔는데 쓸 수 없으면 유추하지 않고 드러낸다 (0.5.0 A-2).
  onSignalUnusable: ({ sessionId, model, reason }) => {
    const workspaceId = signalWorkspaceIds.get(sessionId);
    if (workspaceId) setHookDisabled(workspaceId, model, reason, 'runtime');
  },
});

// onSignalUnusable이 워크스페이스를 알려면 등록 시점 매핑이 필요하다.
const signalWorkspaceIds = new Map<string, string>();

export function registerCapture(args: {
  workspaceId: string;
  sessionId: string;
  model: CliKind;
  workspacePath: string;
  // 훅이 이 세션의 종료 신호를 쓰는 파일. 어댑터가 SpawnOptions로 넘긴다.
  signalFilePath: string;
  // 서브에이전트 세션인가 (0.5.0 B-8). 참이면 기록의 뿌리가 워크스페이스 직하가 아니라 그 세션
  // 폴더이고, 압축과 아카이브 회전이 걸리지 않는다. 소비자(압축·제안·훅 주입)는 직하만 읽으므로
  // 서브의 기록이 애초에 보이지 않는다 — 그래서 소비자 쪽에 필터를 달지 않는다.
  subagent?: boolean;
}): void {
  signalWorkspaceIds.set(args.sessionId, args.workspaceId);
  const workspaceRoot = args.subagent
    ? workspaceStore.getSessionDir(args.workspaceId, args.sessionId)
    : workspaceStore.getWorkspacePath(args.workspaceId);
  manager.register({
    workspaceId: args.workspaceId,
    workspaceRoot,
    workspacePath: args.workspacePath,
    sessionId: args.sessionId,
    model: args.model,
    signalFilePath: args.signalFilePath,
    subagent: args.subagent,
    getDetail: () => getConfig().assistantDetail as TurnsAssistantDetail,
    scheduler: getCompactionScheduler(),
    onTurnFlushed: async ({ workspaceId, sessionId, flushedAt }) => {
      const store = getWorkspaceStore();
      // 옛 sessionRegistry.updateActivity 대체 — workspace.json sessions[]에 lastChattedAt 갱신.
      try {
        await store.updateSessionMeta(workspaceId, sessionId, {
          lastChattedAt: flushedAt,
        });
      } catch {
        /* non-fatal */
      }
      // 하니스가 저장한 이름을 읽어 표시 이름을 맞춘다. 넣지 않은 이름이 있으면 먼저 넣는다
      // (0.11.0 spec/03 §2). 실패는 무시 — 다음 턴 기록 때 다시 읽는다.
      try {
        await syncTitleFromHarness(workspaceId, sessionId);
      } catch {
        /* non-fatal */
      }
    },
  });
}

// 세션 종료 — finalize로 carry의 마지막 열린 턴 flush. deactivate는 panel별 disposeAndFlush가 호출.
export function unregisterCapture(sessionId: string): Promise<void> {
  signalWorkspaceIds.delete(sessionId);
  return manager.unregister(sessionId);
}
