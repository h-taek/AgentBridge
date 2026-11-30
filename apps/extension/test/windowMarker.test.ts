import { strict as assert } from 'assert';
import { promises as fs, existsSync } from 'fs';
import { spawnSync } from 'child_process';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  writeWindowMarker,
  removeWindowMarker,
  listLiveWindowMarkers,
  windowMarkerPath,
} from '@agentbridge/core';

// 끝난 자식 프로세스의 pid — 죽은 pid로 쓴다.
function deadPid(): number {
  const r = spawnSync(process.execPath, ['-e', 'process.stdout.write(String(process.pid))']);
  return Number(r.stdout.toString());
}

async function putMarker(wsDir: string, pid: number, openedAt: number): Promise<void> {
  await fs.mkdir(join(wsDir, 'windows'), { recursive: true });
  await fs.writeFile(windowMarkerPath(wsDir, pid), JSON.stringify({ pid, openedAt }));
}

describe('windowMarker', () => {
  let wsDir: string;

  beforeEach(async () => {
    wsDir = await fs.mkdtemp(join(tmpdir(), 'agentbridge-winmarker-'));
  });
  afterEach(async () => {
    await fs.rm(wsDir, { recursive: true, force: true });
  });

  it('쓰기·목록·지우기 왕복', async () => {
    assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
    const before = Date.now();
    await writeWindowMarker(wsDir);
    assert.ok(existsSync(join(wsDir, 'windows', `${process.pid}.json`)));
    const list = await listLiveWindowMarkers(wsDir);
    assert.equal(list.length, 1);
    assert.equal(list[0].pid, process.pid);
    assert.ok(list[0].openedAt >= before && list[0].openedAt <= Date.now());
    removeWindowMarker(wsDir);
    assert.equal(existsSync(windowMarkerPath(wsDir, process.pid)), false);
    assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
  });

  it('지울 표시가 없어도 던지지 않는다', () => {
    assert.doesNotThrow(() => removeWindowMarker(wsDir));
  });

  it('죽은 pid의 표시는 목록에 없고 파일도 지워진다', async () => {
    const dead = deadPid();
    await putMarker(wsDir, dead, Date.now() - 1000);
    assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
    assert.equal(existsSync(windowMarkerPath(wsDir, dead)), false);
  });

  it('pid가 재사용된 표시(프로세스가 표시보다 늦게 시작)는 거른다', async () => {
    await putMarker(wsDir, process.pid, 0); // 1970년에 열렸다는 표시 — 이 프로세스는 그 뒤에 떴다
    assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
  });

  it('같은 워크스페이스의 두 pid 표시를 openedAt 순으로 모두 돌려준다', async () => {
    // 표시는 프로세스가 뜬 뒤에 열린 것이어야 산다 — 지금 시각 근처로 두고 부모를 한 틱 앞세운다.
    const t = Date.now();
    await putMarker(wsDir, process.pid, t);
    await putMarker(wsDir, process.ppid, t - 1);
    const list = await listLiveWindowMarkers(wsDir);
    assert.deepEqual(list.map((m) => m.pid), [process.ppid, process.pid]);
  });

  it('손상된 표시 파일은 건너뛴다', async () => {
    await fs.mkdir(join(wsDir, 'windows'), { recursive: true });
    await fs.writeFile(join(wsDir, 'windows', '1.json'), '{broken');
    assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
  });
});
