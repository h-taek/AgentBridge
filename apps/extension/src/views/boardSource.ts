// 보드의 한 판을 디스크에서 읽는다 (0.10.0). 부를 때마다 한 번 읽고 끝난다.
// 주기와 감시는 부르는 쪽 몫이다.
//
// 순서: 저장소 workspaces/ 폴더 → 각 폴더의 살아 있는 창 표시 → workspace.json → 창이 있는
// 워크스페이스의 열린 세션만 owner.json·상태 입력. 창이 없는 워크스페이스는 닫힌 카드만 낼 수 있어서,
// workspace.json이 마지막 카드 기간(2주) 안에 바뀐 것만 읽는다.

import { promises as fsp } from 'fs';
import { join } from 'path';
import {
  listLiveWindowMarkers,
  windowProcessStartTime,
  ownerFitsProcess,
  readOwner,
  readSessionActivityInputs,
  computeSessionActivity,
  type SessionActivity,
} from '@agentbridge/core';
import { getWorkspaceStore } from '../core/coreInstances';
import { toLegacy, filterAndSortSessions, setBoardHidden, type SessionMeta } from '../core/sessionRegistry';
import { buildBoard, BOARD_LAST_CARD_WINDOW_MS, type BoardWindowInput, type BoardWindowView } from './boardModel';

export interface ReadBoardOptions {
  now?: number;
  thisPid?: number;
}

export async function readBoard(opts: ReadBoardOptions = {}): Promise<BoardWindowView[]> {
  const store = getWorkspaceStore();
  const now = opts.now ?? Date.now();
  const thisPid = opts.thisPid ?? process.pid;

  let ids: string[];
  try {
    ids = await fsp.readdir(join(store.getGlobalStoragePath(), 'workspaces'));
  } catch {
    return [];
  }

  const windows: BoardWindowInput[] = [];
  const owners = new Map<string, number>();
  const activities = new Map<string, SessionActivity>();
  const key = (wid: string, sid: string): string => `${wid}/${sid}`;

  for (const wid of ids) {
    if (wid.startsWith('.')) continue;
    let wsDir: string;
    try {
      wsDir = store.getWorkspacePath(wid);
    } catch {
      continue; // 워크스페이스 id 모양이 아닌 폴더
    }
    const markers = await listLiveWindowMarkers(wsDir);
    if (markers.length === 0) {
      // 창이 없다. 마지막 대화가 기간 안인 세션이 있으면 workspace.json도 그 안에 바뀌었다.
      try {
        const st = await fsp.stat(join(wsDir, 'workspace.json'));
        if (now - st.mtimeMs > BOARD_LAST_CARD_WINDOW_MS) continue;
      } catch {
        continue;
      }
    }

    let meta;
    try {
      meta = await store.loadWorkspace(wid);
    } catch {
      continue;
    }
    // 왼쪽 목록(getSessions)과 같은 거름·정렬이다.
    const sessions: SessionMeta[] = filterAndSortSessions(meta.sessions).map((s) => toLegacy(wid, s));

    // 표시 pid별 프로세스 시작 시각(캐시). 소유 기록이 그 프로세스의 것인지 가르는 데 쓴다.
    const startedAtOf = new Map<number, number | null>();
    for (const m of markers) startedAtOf.set(m.pid, await windowProcessStartTime(m));

    await Promise.all(
      sessions
        .filter((s) => s.active && markers.length > 0) // 창이 없으면 모든 카드가 닫힌 카드다
        .map(async (s) => {
          const owner = await readOwner(store.getSessionDir(wid, s.sessionId));
          // 소유 pid가 표시의 pid와 같아도, 소유가 그 프로세스가 뜨기 전에 잡힌 것이면 같은 pid를
          // 쓰던 앞선 프로세스의 기록이다. 그런 카드는 만들지 않는다.
          if (owner && ownerFitsProcess(owner.acquiredAt, startedAtOf.get(owner.pid) ?? null)) {
            owners.set(key(wid, s.sessionId), owner.pid);
          }
          const inputs = await readSessionActivityInputs(wsDir, s.sessionId);
          const viewedAt = s.lastOpenedAt ? new Date(s.lastOpenedAt).getTime() : undefined;
          activities.set(key(wid, s.sessionId), computeSessionActivity({ ...inputs, viewedAt }, now));
        }),
    );

    windows.push({
      workspaceId: wid,
      title: meta.title,
      workspacePath: meta.workspacePath,
      // 창이 여럿이면 가장 먼저 열린 창 중 경로를 적은 것. 표시가 오름차순이라 첫 것이 그것이다.
      folderPath: markers.find((m) => m.folderPath)?.folderPath,
      pids: markers.map((m) => m.pid),
      openedAt: markers[0]?.openedAt,
      sessions,
    });
  }

  const board = buildBoard({
    windows,
    ownerPidOf: (wid, sid) => owners.get(key(wid, sid)),
    activityOf: (wid, sid) => activities.get(key(wid, sid)) ?? 'idle',
    sessionDirOf: (wid, sid) => store.getSessionDir(wid, sid),
    thisPid,
    now,
  });

  // 숨긴 세션의 카드가 기간이 지나 보드에서 빠졌으면 숨김을 푼다 — 나중에 다시 쓰면 평범한 카드로
  // 오른다 (spec/05 §7). 숨김 표시가 있는 세션만 보므로 쓰기는 그 순간 한 번뿐이다.
  const onBoard = new Set(board.flatMap((w) => w.cards.map((c) => key(w.workspaceId, c.sessionId))));
  for (const w of windows) {
    for (const s of w.sessions) {
      if (s.boardHiddenAt === undefined || onBoard.has(key(w.workspaceId, s.sessionId))) continue;
      try {
        await setBoardHidden(w.workspaceId, s.sessionId, false);
      } catch {
        // 그 사이 지워진 세션이다. 다음 읽기에서 다시 보지 않는다.
      }
    }
  }
  return board;
}
