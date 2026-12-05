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
  windowMarkerCacheSize,
  windowProcessStartTime,
  ownerFitsProcess,
} from '@agentbridge/core';

// 실제 모듈 객체 — `import * as`는 읽기 전용 래퍼라 execFile을 바꿔 끼울 수 없다.
// eslint-disable-next-line @typescript-eslint/no-require-imports
import cp = require('child_process');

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
    await writeWindowMarker(wsDir, '/projects/here');
    assert.ok(existsSync(join(wsDir, 'windows', `${process.pid}.json`)));
    const raw = JSON.parse(await fs.readFile(windowMarkerPath(wsDir, process.pid), 'utf8'));
    assert.equal(raw.folderPath, '/projects/here', '파일에 창의 폴더 경로가 들어간다');
    const list = await listLiveWindowMarkers(wsDir);
    assert.equal(list.length, 1);
    assert.equal(list[0].pid, process.pid);
    assert.equal(list[0].folderPath, '/projects/here');
    assert.ok(list[0].openedAt >= before && list[0].openedAt <= Date.now());
    removeWindowMarker(wsDir);
    assert.equal(existsSync(windowMarkerPath(wsDir, process.pid)), false);
    assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
  });

  it('경로가 없는 구버전 표시와 경로 모양이 틀린 표시도 받고, 경로만 비운다', async () => {
    const openedAt = Date.now();
    await fs.mkdir(join(wsDir, 'windows'), { recursive: true });
    await fs.writeFile(windowMarkerPath(wsDir, process.pid), JSON.stringify({ pid: process.pid, openedAt }));
    assert.deepEqual(await listLiveWindowMarkers(wsDir), [{ pid: process.pid, openedAt }]);
    await fs.writeFile(
      windowMarkerPath(wsDir, process.pid),
      JSON.stringify({ pid: process.pid, openedAt, folderPath: 42 }),
    );
    assert.deepEqual(await listLiveWindowMarkers(wsDir), [{ pid: process.pid, openedAt }]);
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

  describe('표시 검증 — pid는 양의 정수이고 파일 이름의 숫자와 같아야 한다', () => {
    async function putRaw(name: string, body: unknown): Promise<void> {
      await fs.mkdir(join(wsDir, 'windows'), { recursive: true });
      await fs.writeFile(join(wsDir, 'windows', name), typeof body === 'string' ? body : JSON.stringify(body));
    }
    const t = (): number => Date.now();

    it('파일 이름과 다른 pid를 적은 표시는 받지 않는다', async () => {
      await putRaw('999999.json', { pid: process.pid, openedAt: t() });
      assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
    });

    it('이름이 숫자가 아니거나 앞에 0이 붙은 파일은 받지 않는다', async () => {
      await putRaw('abc.json', { pid: process.pid, openedAt: t() });
      await putRaw(`0${process.pid}.json`, { pid: process.pid, openedAt: t() });
      assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
    });

    for (const [name, pid] of [
      ['0', 0],
      ['-5', -5],
      ['1.5', 1.5],
      ['문자열', String(process.pid)],
      ['NaN 문자열', 'NaN'],
    ] as Array<[string, unknown]>) {
      it(`pid가 ${name}이면 받지 않는다`, async () => {
        await putRaw(`${typeof pid === 'number' ? pid : process.pid}.json`, { pid, openedAt: t() });
        assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
      });
    }

    it('openedAt이 숫자가 아니면 받지 않는다', async () => {
      await putRaw(`${process.pid}.json`, { pid: process.pid, openedAt: 'now' });
      assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
    });

    it('받지 않은 표시 파일은 지우지 않는다(손상·쓰는 중일 수 있다)', async () => {
      await putRaw('999999.json', { pid: process.pid, openedAt: t() });
      await listLiveWindowMarkers(wsDir);
      assert.ok(existsSync(join(wsDir, 'windows', '999999.json')));
    });

    it('이름과 pid가 맞는 정상 표시는 받는다', async () => {
      await putRaw(`${process.pid}.json`, { pid: process.pid, openedAt: t() });
      assert.equal((await listLiveWindowMarkers(wsDir)).length, 1);
    });
  });

  describe('생존 캐시 — (pid, openedAt)마다 /bin/ps를 한 번만 돌린다', () => {
    const real = cp.execFile;
    const mutable = cp as unknown as { execFile: unknown };
    let psCalls: number;
    beforeEach(() => {
      psCalls = 0;
      mutable.execFile = ((file: string, ...rest: unknown[]) => {
        if (file === '/bin/ps') psCalls += 1;
        return (real as unknown as (...a: unknown[]) => unknown)(file, ...rest);
      }) as unknown;
    });
    afterEach(() => {
      mutable.execFile = real;
    });

    it('ps가 멈추면 2초 시한 뒤 시작 시각을 모르는 것으로 보고 pid 생존만 본다', async function () {
      this.timeout(6000);
      let opts: { timeout?: number } | undefined;
      // 콜백을 끝내 부르지 않는 ps — 커널에서 멈춘 ps를 흉내 낸다.
      mutable.execFile = ((file: string, _args: unknown, o: { timeout?: number }) => {
        if (file === '/bin/ps') opts = o;
        return { kill: () => true, on: () => undefined } as unknown;
      }) as unknown;
      const openedAt = Date.now() + 333_000;
      await putMarker(wsDir, process.pid, openedAt);
      const t0 = Date.now();
      const live = await listLiveWindowMarkers(wsDir);
      const took = Date.now() - t0;
      assert.deepEqual(live, [{ pid: process.pid, openedAt }]);
      assert.equal(await windowProcessStartTime({ pid: process.pid, openedAt }), null);
      assert.equal(opts?.timeout, 2000);
      assert.ok(took >= 1900 && took < 4000, `took ${took}ms`);
    });

    it('같은 표시를 거듭 읽어도 ps는 한 번이다', async () => {
      await putMarker(wsDir, process.pid, Date.now() + 111_000);
      for (let i = 0; i < 4; i++) assert.equal((await listLiveWindowMarkers(wsDir)).length, 1);
      assert.equal(psCalls, 1);
    });

    it('openedAt이 다른 표시(창을 다시 불러옴)는 새로 잰다', async () => {
      const at = Date.now() + 222_000;
      await putMarker(wsDir, process.pid, at);
      await listLiveWindowMarkers(wsDir);
      await putMarker(wsDir, process.pid, at + 1);
      await listLiveWindowMarkers(wsDir);
      assert.equal(psCalls, 2);
    });

    it('재사용된 pid(거름)도 판정이 캐시된다', async () => {
      await putMarker(wsDir, process.pid, 12345); // 이 프로세스보다 한참 앞선 openedAt
      assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
      await putMarker(wsDir, process.pid, 12345); // 앞서 지워졌으므로 다시 둔다
      assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
      assert.equal(psCalls, 1);
    });

    it('pid가 죽은 것이 보이면 캐시 항목을 버린다', async () => {
      const child = cp.spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], { stdio: 'ignore' });
      const pid = child.pid as number;
      try {
        await putMarker(wsDir, pid, Date.now());
        const before = windowMarkerCacheSize();
        assert.equal((await listLiveWindowMarkers(wsDir)).length, 1);
        assert.equal(windowMarkerCacheSize(), before + 1);

        const exited = new Promise((r) => child.once('exit', r));
        child.kill('SIGKILL');
        await exited;

        assert.deepEqual(await listLiveWindowMarkers(wsDir), []);
        assert.equal(windowMarkerCacheSize(), before);
        assert.equal(existsSync(windowMarkerPath(wsDir, pid)), false);
      } finally {
        child.kill('SIGKILL');
      }
    });

    it('windowProcessStartTime은 캐시된 시작 시각을 돌려준다(ps 재호출 없음)', async () => {
      const marker = { pid: process.pid, openedAt: Date.now() + 333_000 };
      await putMarker(wsDir, marker.pid, marker.openedAt);
      await listLiveWindowMarkers(wsDir);
      const calls = psCalls;
      const startedAt = await windowProcessStartTime(marker);
      assert.equal(psCalls, calls);
      assert.ok(typeof startedAt === 'number' && startedAt <= Date.now() + 2000);
    });
  });

  describe('ownerFitsProcess — 소유 기록이 그 프로세스의 것인가', () => {
    it('시작 시각 이후에 잡힌 소유는 맞다(여유 2초 안쪽 포함)', () => {
      assert.equal(ownerFitsProcess(10_000, 10_000), true);
      assert.equal(ownerFitsProcess(8_000, 10_000), true); // 정확히 시작 - 2초
      assert.equal(ownerFitsProcess(50_000, 10_000), true);
    });
    it('시작 시각보다 2초 넘게 앞서면 앞선 프로세스의 기록이다', () => {
      assert.equal(ownerFitsProcess(7_999, 10_000), false);
      assert.equal(ownerFitsProcess(0, 10_000), false);
    });
    it('시작 시각이나 acquiredAt을 모르면 pid만 본다', () => {
      assert.equal(ownerFitsProcess(0, null), true);
      assert.equal(ownerFitsProcess(undefined, 10_000), true);
      assert.equal(ownerFitsProcess('x', 10_000), true);
      assert.equal(ownerFitsProcess(Number.NaN, 10_000), true);
    });
  });
});
