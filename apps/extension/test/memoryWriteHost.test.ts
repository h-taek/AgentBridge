// 0.11.0 spec/02 §2 — 모델의 기억 쓰기. 승인 없이 바로 반영되고, 쓰기는 호스트가 한다.
// 봉투는 다른 프로세스에서 JSON으로 건너오므로 모양을 믿지 않고 확인한다.
import { strict as assert } from 'assert';
import { promises as fs } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  parseMemoryWriteRequest,
  applyMemoryWrite,
  requestMemoryWrite,
  WriteError,
  readMemories,
  getGlobalDir,
} from '@agentbridge/core';

const sides = [
  { scope: 'global', profileId: 'default' },
  { scope: 'project', profileId: 'repo' },
];
const addPayload = (fields: Record<string, string> = {}) => ({
  op: 'add',
  sides,
  scope: 'global',
  fields: { name: 'release-flow', description: '발행할 때 읽는다', type: 'feedback', body: '본문', ...fields },
});

describe('memory write — 봉투 확인', () => {
  it('설명은 150자까지 받고 151자와 줄바꿈은 거절한다', () => {
    assert.doesNotThrow(() => parseMemoryWriteRequest(addPayload({ description: 'x'.repeat(150) })));
    assert.throws(() => parseMemoryWriteRequest(addPayload({ description: 'x'.repeat(151) })), WriteError);
    assert.throws(() => parseMemoryWriteRequest(addPayload({ description: '한 줄\n두 줄' })), /한 줄/);
  });

  it('경로를 벗어나는 이름은 거절한다 — 이름이 곧 파일 이름이다', () => {
    assert.throws(() => parseMemoryWriteRequest(addPayload({ name: '../escape' })), /--name/);
  });

  it('바꿀 칸이 없는 update는 거절한다', () => {
    assert.throws(
      () => parseMemoryWriteRequest({ op: 'update', sides, target: 'release-flow', fields: {} }),
      /바꿀 칸이 없다/,
    );
  });
});

describe('memory write — 호스트가 실제로 쓴다', () => {
  let storageRoot: string;

  beforeEach(async () => {
    storageRoot = await fs.mkdtemp(join(tmpdir(), 'agentbridge-memwrite-'));
  });

  afterEach(async () => {
    await fs.rm(storageRoot, { recursive: true, force: true });
  });

  it('add가 대기열 없이 바로 기억이 된다', async () => {
    const out = await applyMemoryWrite(storageRoot, parseMemoryWriteRequest(addPayload()));
    assert.match(out, /기억을 썼다 \(release-flow, 전역\)/);
    const recs = await readMemories(getGlobalDir(storageRoot), 'default', 'global');
    assert.deepEqual(recs.map((r) => [r.name, r.type, r.pinned]), [['release-flow', 'feedback', false]]);
  });
});

describe('memory write — 서브 세션', () => {
  let wsDir: string;

  beforeEach(async () => {
    wsDir = await fs.mkdtemp(join(tmpdir(), 'agentbridge-memsub-'));
    await fs.writeFile(
      join(wsDir, 'workspace.json'),
      JSON.stringify({ sessions: [{ sessionId: 'main-1' }, { sessionId: 'sub-1', parentSessionId: 'main-1' }] }),
    );
  });

  afterEach(async () => {
    await fs.rm(wsDir, { recursive: true, force: true });
  });

  it('서브 세션의 쓰기는 호스트로 보내기 전에 거절한다', async () => {
    await assert.rejects(
      requestMemoryWrite(wsDir, 'sub-1', join(wsDir, 'sessions', 'sub-1'), addPayload()),
      /서브 세션은 기억을 쓰지 않는다/,
    );
  });
});
