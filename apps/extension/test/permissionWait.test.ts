import { strict as assert } from 'assert';
import { promises as fs } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  PERMISSION_WAIT_FILENAME,
  clearPermissionWait,
  readPermissionWait,
  resolvePermissionWaitFile,
} from '@agentbridge/core';

describe('permissionWait — 승인 대기 신호 파일', () => {
  let dir: string;
  beforeEach(async () => {
    dir = await fs.mkdtemp(join(tmpdir(), 'ab-permwait-'));
  });
  afterEach(async () => {
    await fs.rm(dir, { recursive: true, force: true });
  });

  it('파일 이름은 permission-wait.json이다', () => {
    assert.equal(PERMISSION_WAIT_FILENAME, 'permission-wait.json');
    assert.equal(resolvePermissionWaitFile(dir), join(dir, 'permission-wait.json'));
  });

  it('{ agent, event, at }을 읽는다', async () => {
    const file = resolvePermissionWaitFile(dir);
    await fs.writeFile(file, JSON.stringify({ agent: 'codex', event: 'PermissionRequest', at: 42 }));
    assert.deepEqual(await readPermissionWait(file), { agent: 'codex', event: 'PermissionRequest', at: 42 });
  });

  it('없거나 깨졌거나 at이 숫자가 아니면 undefined다', async () => {
    const file = resolvePermissionWaitFile(dir);
    assert.equal(await readPermissionWait(file), undefined);
    await fs.writeFile(file, '{ 깨짐');
    assert.equal(await readPermissionWait(file), undefined);
    await fs.writeFile(file, JSON.stringify({ agent: 'claude', event: 'x', at: 'now' }));
    assert.equal(await readPermissionWait(file), undefined);
  });

  it('clearPermissionWait은 파일을 지우고, 없어도 조용하다', async () => {
    const file = resolvePermissionWaitFile(dir);
    await fs.writeFile(file, JSON.stringify({ agent: 'claude', event: 'PermissionRequest', at: 1 }));
    await clearPermissionWait(dir);
    await assert.rejects(() => fs.access(file));
    await clearPermissionWait(dir); // 없는 파일 — 던지지 않는다
    await clearPermissionWait(join(dir, 'no-such-folder'));
  });
});
