// 0.11.0 spec/02 §6 — 옛 형식(`docs/<분류>/<슬러그>.md`, `# 제목 / ## Summary / ...`)을 새 형식으로 옮긴다.
import { strict as assert } from 'assert';
import { promises as fsp } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { migrateLegacyMemory, getGlobalDir, profileDocsDir, readMemories } from '@agentbridge/core';

const legacy = (summary: string, details: string, tags = '') =>
  `# 제목\n\n## Summary\n\n${summary}\n\n${tags ? `## Tags\n\n${tags}\n\n` : ''}## Index Entries\n\n- 배포\n\n## Details\n\n${details}\n`;

describe('memoryMigrate (0.11.0 spec/02 §6)', () => {
  let tmp: string;
  let g: string;
  let docs: string;

  beforeEach(async () => {
    tmp = await fsp.mkdtemp(join(tmpdir(), 'ab-migrate-'));
    g = getGlobalDir(tmp);
    docs = profileDocsDir(g, 'default');
  });

  afterEach(async () => {
    if (tmp) await fsp.rm(tmp, { recursive: true, force: true });
  });

  async function put(rel: string, raw: string): Promise<void> {
    await fsp.mkdir(join(docs, rel, '..'), { recursive: true });
    await fsp.writeFile(join(docs, rel), raw, 'utf8');
  }

  it('workflows 파일을 feedback으로, 고정·설명·본문을 옮기고 검색 키워드 절과 분류 폴더를 남기지 않는다', async () => {
    await put(
      'workflows/git-flow-1x4akpb.md',
      legacy('main은 릴리스 전용이다.\n태그를 단다.', '본문 첫 줄\n\n## 본문 안 제목\n\n끝', '- pinned'),
    );
    await migrateLegacyMemory(g);
    const raw = await fsp.readFile(join(docs, 'git-flow.md'), 'utf8');
    assert.equal(
      raw,
      '---\nname: git-flow\ndescription: main은 릴리스 전용이다. 태그를 단다.\nmetadata:\n  type: feedback\n  pinned: true\n---\n\n' +
        '본문 첫 줄\n\n## 본문 안 제목\n\n끝\n',
    );
    assert.equal(await fsp.stat(join(docs, 'workflows')).catch(() => null), null);
  });

  it('해시만 다른 두 파일은 둘 다 남는다 — 하나는 해시를 단다', async () => {
    await put('workflows/release-0aaaaaa.md', legacy('a', '첫째 본문'));
    await put('conventions/release-1bbbbbb.md', legacy('b', '둘째 본문'));
    await migrateLegacyMemory(g);
    const recs = await readMemories(g, 'default');
    assert.equal(recs.length, 2);
    assert.deepEqual(recs.map((r) => r.body).sort(), ['둘째 본문', '첫째 본문']);
    assert.ok(recs.some((r) => r.name === 'release'));
  });

  it('해시가 아닌 7자 낱말로 끝나는 이름은 자르지 않는다', async () => {
    await put('repos/session-capture.md', legacy('a', 'b'));
    await migrateLegacyMemory(g);
    assert.deepEqual((await readMemories(g, 'default')).map((r) => r.name), ['session-capture']);
  });

  it('백업 자리를 못 쓰면 아무것도 바꾸지 않는다', async () => {
    const raw = legacy('a', 'b');
    await put('workflows/keep-0aaaaaa.md', raw);
    await fsp.writeFile(join(g, 'backups'), 'not a folder', 'utf8');
    await assert.rejects(migrateLegacyMemory(g));
    assert.equal(await fsp.readFile(join(docs, 'workflows', 'keep-0aaaaaa.md'), 'utf8'), raw);
  });

  it('두 번째 실행은 옮긴 파일을 건드리지 않고 백업도 새로 뜨지 않는다', async () => {
    await put('workflows/once-0aaaaaa.md', legacy('a', 'b'));
    const first = await migrateLegacyMemory(g);
    const before = await fsp.readFile(join(docs, 'once.md'), 'utf8');
    const second = await migrateLegacyMemory(g);
    assert.equal(first.migrated, 1);
    assert.deepEqual(second, { migrated: 0, backupDir: null });
    assert.equal(await fsp.readFile(join(docs, 'once.md'), 'utf8'), before);
  });
});
