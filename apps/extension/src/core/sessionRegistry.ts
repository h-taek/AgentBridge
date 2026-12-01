// 2026-06-01 Phase 6.B: 옛 코어 sessionRegistry(sessions.json 별도 파일 패턴) 폐기.
// 새 schema(workspace.json sessions[] 통합) + workspaceStore.addSession 등 호출로 위임.
//
// 필드 매핑 (LegacySessionMeta → SessionMeta):
//   active            → closedAt === null
//   name              → title ?? CLI_DISPLAY_NAME[model]
//   lastActiveAt      → lastChattedAt ?? createdAt
//   turnCount         → (drop, UI 미사용)

import type { CliKind } from '../shared/types';
import {
  CLI_DISPLAY_NAME,
  readCapturedSessionId,
  resolveHookCaptureFile,
  type SessionMeta as CoreSessionMeta,
} from '@agentbridge/core';
import { getWorkspaceStore } from './coreInstances';

// 옛 호출처가 sessionId를 외부 발급해 넘기던 패턴을 유지하기 위해 sessionId override 지원 wrapper.
// 진짜로는 코어 workspaceStore.addSession이 sid를 자체 발급하지만, 익스텐션 코드 다수가
// 외부에서 미리 발급된 sid를 사용해 등록하므로 단계적 마이그레이션을 위해 보존.

export interface SessionMeta {
  sessionId: string;
  workspaceId: string;
  model: CliKind;
  // 옛 LegacySessionMeta 필드 호환용 — 호출처는 점진적으로 새 필드로 마이그레이션.
  name: string;
  createdAt: string;
  lastActiveAt: string;
  active: boolean;
  modelSessionId?: string;
  parentSessionId?: string;
  lastOpenedAt?: string;
  // 서브에 발급한 교량 이름. 정리(worktree·브랜치 삭제)가 이 값으로 대상을 찾는다 (0.5.0 B-7).
  agentName?: string;
  // 서브에 지정된 모델 이름과 effort (0.8.0). 다시 열 때 하니스 인자로 돌려 넣는다.
  subModel?: string;
  subEffort?: string;
  // 보드에서 숨긴 시각 (0.10.0 spec/05 §7).
  boardHiddenAt?: string;
}

export function toLegacy(workspaceId: string, s: CoreSessionMeta): SessionMeta {
  return {
    sessionId: s.sessionId,
    workspaceId,
    model: s.model,
    name: s.title ?? CLI_DISPLAY_NAME[s.model],
    createdAt: s.createdAt,
    lastActiveAt: s.lastChattedAt ?? s.createdAt,
    active: s.closedAt === null,
    modelSessionId: s.modelSessionId ?? undefined,
    parentSessionId: s.parentSessionId,
    lastOpenedAt: s.lastOpenedAt,
    agentName: s.agentName,
    subModel: s.subModel,
    subEffort: s.subEffort,
    boardHiddenAt: s.boardHiddenAt,
  };
}

export async function registerSession(
  workspaceId: string,
  sessionId: string,
  model: CliKind,
): Promise<SessionMeta> {
  // 호출처가 발급한 sessionId(= AgentBridge 세션 ID: PTY spawn·webview state·패널 키)를
  // 그대로 workspace.json에 저장한다. 과거엔 이 id를 버리고 addSession이 새 UUID를 발급해,
  // 이후 setModelSessionId(workspaceId, 이 sessionId)가 "session not found"로 실패(삼켜짐)
  // → codex/agy의 modelSessionId가 영속화되지 않아 resume이 항상 깨졌다 (V-04).
  const created = await getWorkspaceStore().addSession(workspaceId, model, 'cli', sessionId);
  return toLegacy(workspaceId, created);
}

export async function updateSessionActivity(workspaceId: string, sessionId: string): Promise<void> {
  await getWorkspaceStore().updateSessionMeta(workspaceId, sessionId, {
    lastChattedAt: new Date().toISOString(),
  });
}

export async function setModelSessionId(
  workspaceId: string,
  sessionId: string,
  modelSessionId: string,
): Promise<void> {
  await getWorkspaceStore().updateSessionMeta(workspaceId, sessionId, { modelSessionId });
}

export async function markSessionClosed(workspaceId: string, sessionId: string): Promise<void> {
  await getWorkspaceStore().updateSessionMeta(workspaceId, sessionId, {
    closedAt: new Date().toISOString(),
  });
}

export async function resetAllSessionsActive(workspaceId: string): Promise<void> {
  const ws = await getWorkspaceStore().loadWorkspace(workspaceId);
  const now = new Date().toISOString();
  for (const s of ws.sessions) {
    if (s.closedAt === null) {
      await getWorkspaceStore().updateSessionMeta(workspaceId, s.sessionId, { closedAt: now });
    }
  }
}

export async function markSessionActive(workspaceId: string, sessionId: string): Promise<void> {
  await getWorkspaceStore().updateSessionMeta(workspaceId, sessionId, {
    closedAt: null,
    lastChattedAt: new Date().toISOString(),
  });
}

// 사용자가 이 세션을 열어본 시각을 갱신한다. 완료 표시를 끄는 기준 (0.5.0 B-2).
export async function markSessionOpened(workspaceId: string, sessionId: string): Promise<void> {
  await getWorkspaceStore().updateSessionMeta(workspaceId, sessionId, {
    lastOpenedAt: new Date().toISOString(),
  });
}

export async function renameSession(
  workspaceId: string,
  sessionId: string,
  name: string,
): Promise<void> {
  await getWorkspaceStore().updateSessionMeta(workspaceId, sessionId, { title: name });
}

// 보드 숨김을 켜고 끈다 (0.10.0 spec/05 §7).
export async function setBoardHidden(workspaceId: string, sessionId: string, hidden: boolean): Promise<void> {
  await getWorkspaceStore().updateSessionMeta(workspaceId, sessionId, {
    boardHiddenAt: hidden ? new Date().toISOString() : undefined,
  });
}

// 워크스페이스 이름(보드 박스 이름표)을 바꾼다. 폴더 이름은 그대로다 (0.10.0 spec/05 §8).
export async function renameWorkspace(workspaceId: string, title: string): Promise<void> {
  await getWorkspaceStore().updateWorkspaceMeta(workspaceId, { title });
}

export async function deleteSession(workspaceId: string, sessionId: string): Promise<void> {
  await getWorkspaceStore().deleteSession(workspaceId, sessionId);
}

// 왼쪽 목록의 거름·정렬. 열린 창 보드도 같은 규칙으로 세션을 늘어놓으므로 한 곳에 둔다.
//   - 정리된 서브는 뺀다 (0.5.0 B-7). 레코드를 남기는 이유는 이름 재사용의 마지막 사용 시각 하나뿐이고,
//     열 수도 이어갈 수도 없는 행을 목록에 두면 그것대로 고장으로 보인다.
//   - 열린 것(closedAt === null)이 먼저, 그 안에서 lastChattedAt/createdAt 내림차순.
export function filterAndSortSessions<
  T extends { closedAt: string | null; cleanedAt?: string; lastChattedAt?: string; createdAt: string },
>(sessions: readonly T[]): T[] {
  return sessions
    .filter((s) => !s.cleanedAt)
    .sort((a, b) => {
      const aActive = a.closedAt === null;
      const bActive = b.closedAt === null;
      if (aActive !== bActive) return aActive ? -1 : 1;
      const aTs = a.lastChattedAt ?? a.createdAt;
      const bTs = b.lastChattedAt ?? b.createdAt;
      return bTs.localeCompare(aTs);
    });
}

export async function getSessions(workspaceId: string): Promise<SessionMeta[]> {
  const ws = await getWorkspaceStore().loadWorkspace(workspaceId);
  return filterAndSortSessions(ws.sessions).map((s) => toLegacy(workspaceId, s));
}

// 자동 명명이 어느 하니스로 돌지 고른다 (0.5.0 W7).
//
// 명명은 그 세션 하나를 위한 짧은 호출이라, 지금 사용자가 실제로 쓰고 있는 하니스로 도는 것이
// 자연스럽다. 열려 있는 메인 세션 중 가장 최근에 대화한 것을 고르고, 그런 세션이 없으면
// 명명 대상 세션 자신의 하니스로 떨어진다. 서브 세션은 사용자가 고른 자리가 아니라 제외한다.
export function pickNamingCli(sessions: SessionMeta[], fallback: CliKind): CliKind {
  const openMains = sessions.filter((s) => s.active && !s.parentSessionId);
  if (openMains.length === 0) return fallback;
  const latest = openMains.reduce((a, b) => (b.lastActiveAt.localeCompare(a.lastActiveAt) > 0 ? b : a));
  return latest.model;
}

// 미확정으로 남은 세션 id를 회수한다 (0.5.0 A-1).
//
// codex·agy는 세션 id를 훅이 알려준다. 훅이 캡처 파일을 쓰기 전에 탭이 닫히면 감시자는 죽지만
// 파일은 세션 폴더에 남는다. 다음에 그 세션을 열 때 그 값을 읽어 소급 귀속시켜, 기동 인자를
// 만들기 전에 resume 대상이 잡히게 한다. claude는 우리가 id를 발급하므로 대상이 아니다.
export async function reclaimPendingModelSessionId(session: SessionMeta): Promise<string | undefined> {
  if (session.modelSessionId) return session.modelSessionId;
  if (session.model === 'claude') return undefined;
  const wsDir = getWorkspaceStore().getWorkspacePath(session.workspaceId);
  const captured = await readCapturedSessionId(resolveHookCaptureFile(wsDir, session.sessionId));
  if (!captured) return undefined;
  await setModelSessionId(session.workspaceId, session.sessionId, captured);
  return captured;
}
