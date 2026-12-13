import { strict as assert } from 'assert';
import { promises as fs } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  readClaudeSessionName,
  readCodexThreadName,
  readAgyConversationTitle,
  writeAgyTitleFile,
} from '@agentbridge/core';

// 하니스가 저장한 이름 읽기·쓰기 (0.11.0 spec/03 §2·§3, 저장 모양은 research/04).
describe('하니스 세션 이름 읽기·쓰기', () => {
  let home: string;

  beforeEach(async () => {
    home = await fs.mkdtemp(join(tmpdir(), 'ab-harness-name-'));
  });

  afterEach(async () => {
    await fs.rm(home, { recursive: true, force: true });
  });

  it('claude — 사용자가 정한 이름 뒤에 자동 이름이 더 붙어도 사용자가 정한 이름을 읽는다', async () => {
    const dir = join(home, '.claude', 'projects', '-work');
    await fs.mkdir(dir, { recursive: true });
    const line = (o: object) => JSON.stringify(o) + '\n';
    await fs.writeFile(
      join(dir, 's1.jsonl'),
      line({ type: 'ai-title', aiTitle: '자동 1', sessionId: 's1' }) +
        line({ type: 'custom-title', customTitle: '내 이름', sessionId: 's1' }) +
        line({ type: 'ai-title', aiTitle: '자동 2', sessionId: 's1' }),
    );
    await fs.writeFile(
      join(dir, 's2.jsonl'),
      line({ type: 'ai-title', aiTitle: '자동 1', sessionId: 's2' }) +
        line({ type: 'ai-title', aiTitle: '자동 2', sessionId: 's2' }),
    );
    assert.equal(await readClaudeSessionName('s1', home), '내 이름');
    assert.equal(await readClaudeSessionName('s2', home), '자동 2');
  });

  it('codex — 그 스레드의 마지막 줄 이름을 읽는다', async () => {
    await fs.mkdir(join(home, '.codex'));
    const line = (id: string, name: string) => JSON.stringify({ id, thread_name: name }) + '\n';
    await fs.writeFile(
      join(home, '.codex', 'session_index.jsonl'),
      line('t1', '옛 이름') + line('t2', '다른 스레드') + line('t1', '새 이름'),
    );
    assert.equal(await readCodexThreadName('t1', home), '새 이름');
  });

  it('agy — 따옴표·역슬래시가 든 이름을 protobuf 텍스트 이스케이프로 쓰고 다시 풀어 읽는다', async () => {
    await fs.mkdir(join(home, '.gemini', 'antigravity-cli', 'annotations'), { recursive: true });
    const file = join(home, '.gemini', 'antigravity-cli', 'annotations', 'c1.pbtxt');
    await fs.writeFile(file, 'title:"옛 이름"');

    await writeAgyTitleFile('c1', 'a"b\\c', home);

    assert.equal(await fs.readFile(file, 'utf8'), 'title:"a\\"b\\\\c"');
    assert.equal(await readAgyConversationTitle('c1', home), 'a"b\\c');
  });
});
