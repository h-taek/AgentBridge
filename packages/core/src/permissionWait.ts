// 승인 대기 신호 — 하니스가 도구 실행 승인을 묻는 순간 훅 헬퍼가 세션 폴더에 쓴다.
//
// 내용은 시각이 전부다. 이 파일이 있다는 것만으로 승인 대기가 되지 않는다. 판정은
// sessionStatus가 턴 시작 시각과 비교해서 한다(턴이 돌지 않으면 대기가 아니다).

import { promises as fs } from 'fs';
import { join } from 'path';
import type { CliKind } from './shared/cli';

export const PERMISSION_WAIT_FILENAME = 'permission-wait.json';

export interface PermissionWait {
  agent: CliKind;
  event: string;
  at: number;
}

export function resolvePermissionWaitFile(sessionDir: string): string {
  return join(sessionDir, PERMISSION_WAIT_FILENAME);
}

// 파일의 at을 읽는다. 없거나 형식이 어긋나면 undefined.
export async function readPermissionWait(path: string): Promise<PermissionWait | undefined> {
  let obj: unknown;
  try {
    obj = JSON.parse(await fs.readFile(path, 'utf8'));
  } catch {
    return undefined;
  }
  if (!obj || typeof obj !== 'object') return undefined;
  const o = obj as Record<string, unknown>;
  if (typeof o.at !== 'number' || !Number.isFinite(o.at)) return undefined;
  const agent = o.agent === 'claude' || o.agent === 'codex' || o.agent === 'agy' ? o.agent : undefined;
  if (!agent) return undefined;
  return { agent, event: typeof o.event === 'string' ? o.event : '', at: o.at };
}

// 승인 대기를 푼다. 파일이 없으면 조용히 넘어간다.
export async function clearPermissionWait(sessionDir: string): Promise<void> {
  try {
    await fs.unlink(resolvePermissionWaitFile(sessionDir));
  } catch {
    /* 없거나 이미 지워졌다 */
  }
}
