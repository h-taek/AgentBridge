// 열린 창 표시 (0.10.0 열린 창 덱) — 창마다 파일 하나를 워크스페이스 폴더에 둔다.
//
// 덱은 '지금 열려 있는 창'을 이 파일로 안다. 창마다 따로 두는 이유는 같은 워크스페이스를 연 창이
// 둘이어도(다른 앱 포함) 서로 덮어쓰지 않게 하려는 것이다. 정상 종료에서는 deactivate가 지우고,
// 비정상 종료로 남은 표시는 읽는 쪽이 pid 생존으로 걸러 지운다.
// 파일: <워크스페이스 폴더>/windows/<pid>.json = { pid, openedAt }

import { promises as fsp, rmSync } from 'fs';
import { join } from 'path';
import { execFile } from 'child_process';
import { isPidAlive } from './fileLock';

export interface WindowMarker {
  pid: number; // 창을 띄운 익스텐션 호스트 pid
  openedAt: number; // epoch ms
}

export function windowMarkersDir(wsDir: string): string {
  return join(wsDir, 'windows');
}

export function windowMarkerPath(wsDir: string, pid: number): string {
  return join(windowMarkersDir(wsDir), `${pid}.json`);
}

// 지금 프로세스의 표시를 쓴다. 다시 부르면 openedAt이 새로 찍힌다.
export async function writeWindowMarker(wsDir: string): Promise<void> {
  const marker: WindowMarker = { pid: process.pid, openedAt: Date.now() };
  const path = windowMarkerPath(wsDir, marker.pid);
  await fsp.mkdir(windowMarkersDir(wsDir), { recursive: true });
  const tmp = `${path}.${process.pid}.${Date.now()}.tmp`;
  await fsp.writeFile(tmp, JSON.stringify(marker), 'utf8');
  await fsp.rename(tmp, path);
}

// 지금 프로세스의 표시를 지운다. deactivate에서 부르므로 동기다.
export function removeWindowMarker(wsDir: string): void {
  try {
    rmSync(windowMarkerPath(wsDir, process.pid), { force: true });
  } catch {
    /* 지울 수 없어도 종료를 막지 않는다 — 읽는 쪽이 pid 생존으로 거른다 */
  }
}

// 살아 있는 표시만 openedAt 오름차순으로 돌려준다. 죽은 표시는 best-effort로 지운다.
export async function listLiveWindowMarkers(wsDir: string): Promise<WindowMarker[]> {
  const dir = windowMarkersDir(wsDir);
  let names: string[];
  try {
    names = await fsp.readdir(dir);
  } catch {
    return [];
  }
  const live: WindowMarker[] = [];
  for (const name of names) {
    if (!name.endsWith('.json')) continue;
    const path = join(dir, name);
    const marker = await readMarker(path);
    if (!marker) continue;
    if (await isMarkerLive(marker)) {
      live.push(marker);
    } else {
      await fsp.rm(path, { force: true }).catch(() => undefined);
    }
  }
  return live.sort((a, b) => a.openedAt - b.openedAt || a.pid - b.pid);
}

async function readMarker(path: string): Promise<WindowMarker | null> {
  try {
    const parsed = JSON.parse(await fsp.readFile(path, 'utf8')) as Partial<WindowMarker>;
    if (typeof parsed.pid !== 'number' || typeof parsed.openedAt !== 'number') return null;
    return { pid: parsed.pid, openedAt: parsed.openedAt };
  } catch {
    return null; // 손상·쓰는 중 — 지우지 않고 건너뛴다
  }
}

// 살아 있는 pid의 프로세스 시작 시각(epoch ms). 못 구하면 null. sessionOwner와 같은 방식이다.
function processStartTime(pid: number): Promise<number | null> {
  return new Promise((resolve) => {
    execFile(
      '/bin/ps',
      ['-o', 'lstart=', '-p', String(pid)],
      { env: { ...process.env, LC_ALL: 'C' } },
      (err, stdout) => {
        if (err) return resolve(null);
        const ms = Date.parse(stdout.trim());
        resolve(Number.isNaN(ms) ? null : ms);
      },
    );
  });
}

// pid 재사용 가드 — pid 생존 + 프로세스 시작 시각 ≤ openedAt + 여유. 비정상 종료로 남은 표시의
// pid를 OS가 다른 프로세스에 다시 주면, 그 프로세스는 openedAt 뒤에 시작했으므로 걸러진다.
// 시작 시각을 못 구하면 pid 생존만 본다.
const START_TIME_TOLERANCE_MS = 2000;
async function isMarkerLive(marker: WindowMarker): Promise<boolean> {
  if (!isPidAlive(marker.pid)) return false;
  const startedAt = await processStartTime(marker.pid);
  if (startedAt === null) return true;
  return startedAt <= marker.openedAt + START_TIME_TOLERANCE_MS;
}
