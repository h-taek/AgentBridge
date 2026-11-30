// 열린 창 표시 (0.10.0 열린 창 덱) — 창마다 파일 하나를 워크스페이스 폴더에 둔다.
//
// 덱은 '지금 열려 있는 창'을 이 파일로 안다. 창마다 따로 두는 이유는 같은 워크스페이스를 연 창이
// 둘이어도(다른 앱 포함) 서로 덮어쓰지 않게 하려는 것이다. 정상 종료에서는 deactivate가 지우고,
// 비정상 종료로 남은 표시는 읽는 쪽이 pid 생존으로 걸러 지운다.
// 파일: <워크스페이스 폴더>/windows/<pid>.json = { pid, openedAt, folderPath }

import { promises as fsp, rmSync } from 'fs';
import { join } from 'path';
import { execFile } from 'child_process';
import { isPidAlive } from './fileLock';

export interface WindowMarker {
  pid: number; // 창을 띄운 익스텐션 호스트 pid
  openedAt: number; // epoch ms
  // 그 창이 연 폴더의 경로. 덱이 그 창을 다시 열 때 이 경로를 쓴다. 구버전이 쓴 표시에는 없다.
  folderPath?: string;
}

export function windowMarkersDir(wsDir: string): string {
  return join(wsDir, 'windows');
}

export function windowMarkerPath(wsDir: string, pid: number): string {
  return join(windowMarkersDir(wsDir), `${pid}.json`);
}

// 지금 프로세스의 표시를 쓴다. 다시 부르면 openedAt이 새로 찍힌다.
export async function writeWindowMarker(wsDir: string, folderPath: string): Promise<void> {
  const marker: WindowMarker = { pid: process.pid, openedAt: Date.now(), folderPath };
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
    const marker = await readMarker(path, name);
    if (!marker) continue;
    if (await isMarkerLive(marker)) {
      live.push(marker);
    } else {
      await fsp.rm(path, { force: true }).catch(() => undefined);
    }
  }
  return live.sort((a, b) => a.openedAt - b.openedAt || a.pid - b.pid);
}

// 표시는 pid가 양의 정수이고 파일 이름의 숫자와 같을 때만 받는다. 이름과 다른 pid를 적은 파일이
// 남의 pid 생존을 흉내 내거나 엉뚱한 프로세스에 생존 질의를 보내지 못하게 한다.
async function readMarker(path: string, fileName: string): Promise<WindowMarker | null> {
  try {
    const parsed = JSON.parse(await fsp.readFile(path, 'utf8')) as Partial<WindowMarker>;
    const { pid, openedAt, folderPath } = parsed;
    if (typeof pid !== 'number' || !Number.isInteger(pid) || pid <= 0) return null;
    if (typeof openedAt !== 'number' || !Number.isFinite(openedAt)) return null;
    if (fileName !== `${pid}.json`) return null;
    // 경로는 있으면 싣는다. 모양이 틀리면 버리고 표시 자체는 받는다 — 구버전 표시와 같은 취급이다.
    return typeof folderPath === 'string' && folderPath ? { pid, openedAt, folderPath } : { pid, openedAt };
  } catch {
    return null; // 손상·쓰는 중 — 지우지 않고 건너뛴다
  }
}

// /bin/ps를 기다리는 시한. 넘으면 시작 시각을 모르는 것으로 보고 pid 생존만 본다.
const PS_TIMEOUT_MS = 2000;

// 살아 있는 pid의 프로세스 시작 시각(epoch ms). 못 구하면 null. sessionOwner와 같은 방식이다.
// ps가 멈춰도 시한이 지나면 null로 끝난다 — 자식을 죽이고, 죽지 않아 콜백이 오지 않아도 따로 끝낸다.
function processStartTime(pid: number): Promise<number | null> {
  return new Promise((resolve) => {
    let settled = false;
    const settle = (value: number | null): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve(value);
    };
    const timer = setTimeout(() => settle(null), PS_TIMEOUT_MS);
    execFile(
      '/bin/ps',
      ['-o', 'lstart=', '-p', String(pid)],
      { env: { ...process.env, LC_ALL: 'C' }, timeout: PS_TIMEOUT_MS, killSignal: 'SIGKILL' },
      (err, stdout) => {
        if (err) return settle(null);
        const ms = Date.parse(stdout.trim());
        settle(Number.isNaN(ms) ? null : ms);
      },
    );
  });
}

// 생존 판정 캐시 — (pid, openedAt)마다 프로세스 시작 시각을 한 번만 구한다. 덱이 4초마다 읽는데
// 그때마다 /bin/ps를 띄우지 않으려는 것이다. 시작 시각은 프로세스가 사는 동안 바뀌지 않으므로
// 판정 결과도 그대로다. pid가 죽은 것이 보이면 항목을 버린다 — 같은 pid가 새 프로세스로 돌아와도
// (openedAt이 다르므로) 새 항목으로 다시 잰다.
interface MarkerVerdict {
  startedAt: number | null; // 못 구했으면 null
  live: boolean; // 재사용된 pid가 아닌가
}
const verdictCache = new Map<string, MarkerVerdict>();
const verdictKey = (marker: WindowMarker): string => `${marker.pid}:${marker.openedAt}`;

async function verdictOf(marker: WindowMarker): Promise<MarkerVerdict> {
  const key = verdictKey(marker);
  const cached = verdictCache.get(key);
  if (cached) return cached;
  const startedAt = await processStartTime(marker.pid);
  const verdict: MarkerVerdict = {
    startedAt,
    live: startedAt === null || startedAt <= marker.openedAt + START_TIME_TOLERANCE_MS,
  };
  verdictCache.set(key, verdict);
  return verdict;
}

// pid 재사용 가드 — pid 생존 + 프로세스 시작 시각 ≤ openedAt + 여유. 비정상 종료로 남은 표시의
// pid를 OS가 다른 프로세스에 다시 주면, 그 프로세스는 openedAt 뒤에 시작했으므로 걸러진다.
// 시작 시각을 못 구하면 pid 생존만 본다.
const START_TIME_TOLERANCE_MS = 2000;
async function isMarkerLive(marker: WindowMarker): Promise<boolean> {
  if (!isPidAlive(marker.pid)) {
    verdictCache.delete(verdictKey(marker));
    return false;
  }
  return (await verdictOf(marker)).live;
}

// 그 표시를 쓴 프로세스의 시작 시각(캐시). 못 구하면 null. 세션 소유자가 정말 그 창의
// 프로세스인지 가를 때 쓴다.
export async function windowProcessStartTime(marker: WindowMarker): Promise<number | null> {
  return (await verdictOf(marker)).startedAt;
}

// 세션 소유 기록(acquiredAt)이 그 프로세스의 것일 수 있는가. 소유는 프로세스가 뜬 뒤에 잡히므로
// acquiredAt이 시작 시각보다 여유(2초) 넘게 앞서면 같은 pid를 쓰던 앞선 프로세스의 기록이다.
// 시작 시각이나 acquiredAt을 모르면 pid만 본다.
export function ownerFitsProcess(acquiredAt: unknown, startedAt: number | null): boolean {
  if (startedAt === null || typeof acquiredAt !== 'number' || !Number.isFinite(acquiredAt)) return true;
  return acquiredAt >= startedAt - START_TIME_TOLERANCE_MS;
}

// 시험용 — 캐시에 든 항목 수.
export function windowMarkerCacheSize(): number {
  return verdictCache.size;
}
