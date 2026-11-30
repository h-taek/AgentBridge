// 열린 창 덱의 한 판을 디스크에서 읽는다 (0.10.0). 부를 때마다 한 번 읽고 끝난다.
// 주기와 감시는 부르는 쪽 몫이다.
//
// 순서: 저장소 workspaces/ 폴더 → 각 폴더의 살아 있는 창 표시 → 표시가 있는 워크스페이스만
// workspace.json → 열린 세션만 owner.json·상태 입력. 창이 없는 워크스페이스는 workspace.json도 안 읽는다.

import { promises as fsp } from 'fs';
import { join } from 'path';
import {
  listLiveWindowMarkers,
  readOwner,
  readSessionActivityInputs,
  computeSessionActivity,
  type SessionActivity,
} from '@agentbridge/core';
import { getWorkspaceStore } from '../core/coreInstances';
import { toLegacy, type SessionMeta } from '../core/sessionRegistry';
import { buildDeck, type DeckWindowInput, type DeckWindowView } from './deckModel';

export interface ReadDeckOptions {
  now?: number;
  thisPid?: number;
}

export async function readDeck(opts: ReadDeckOptions = {}): Promise<DeckWindowView[]> {
  const store = getWorkspaceStore();
  const now = opts.now ?? Date.now();
  const thisPid = opts.thisPid ?? process.pid;

  let ids: string[];
  try {
    ids = await fsp.readdir(join(store.getGlobalStoragePath(), 'workspaces'));
  } catch {
    return [];
  }

  const windows: DeckWindowInput[] = [];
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
    if (markers.length === 0) continue;

    let meta;
    try {
      meta = await store.loadWorkspace(wid);
    } catch {
      continue;
    }
    // 왼쪽 목록(getSessions)과 같은 거름·정렬이다: 정리된 서브 제외, 열린 것 먼저, 최근 대화 순.
    const sessions: SessionMeta[] = meta.sessions
      .filter((s) => !s.cleanedAt)
      .slice()
      .sort((a, b) => {
        const aActive = a.closedAt === null;
        const bActive = b.closedAt === null;
        if (aActive !== bActive) return aActive ? -1 : 1;
        return (b.lastChattedAt ?? b.createdAt).localeCompare(a.lastChattedAt ?? a.createdAt);
      })
      .map((s) => toLegacy(wid, s));

    await Promise.all(
      sessions
        .filter((s) => s.active)
        .map(async (s) => {
          const owner = await readOwner(store.getSessionDir(wid, s.sessionId));
          if (owner) owners.set(key(wid, s.sessionId), owner.pid);
          const inputs = await readSessionActivityInputs(wsDir, s.sessionId);
          const viewedAt = s.lastOpenedAt ? new Date(s.lastOpenedAt).getTime() : undefined;
          activities.set(key(wid, s.sessionId), computeSessionActivity({ ...inputs, viewedAt }, now));
        }),
    );

    windows.push({
      workspaceId: wid,
      title: meta.title,
      workspacePath: meta.workspacePath,
      pids: markers.map((m) => m.pid),
      openedAt: markers[0].openedAt,
      sessions,
    });
  }

  return buildDeck({
    windows,
    ownerPidOf: (wid, sid) => owners.get(key(wid, sid)),
    activityOf: (wid, sid) => activities.get(key(wid, sid)) ?? 'idle',
    sessionDirOf: (wid, sid) => store.getSessionDir(wid, sid),
    thisPid,
    now,
  });
}
