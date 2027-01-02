import { describe, it } from 'node:test';
import { strict as assert } from 'node:assert';
import { insertion, mention } from '../src/mention/index.ts';

describe('mention', () => {
  // 잡는 결함: 공백 없는 경로까지 감싸거나(`\s` 대신 `s`를 보면 'session'이 든 경로가 감싸진다), 공백 든 경로를 감싸지 않거나,
  // 안의 큰따옴표를 그대로 두어 하니스가 경로를 중간에서 끊는다. 작업 폴더 안 경로를 줄이지 않거나, 이름 앞부분만 같은 형제 폴더
  // (`/ws/app2`)나 폴더 자신까지 줄인다. 익스텐션 · 데스크톱 세션 탭이 이 함수 하나를 쓴다.
  it('makes the path relative inside the working folder and quotes only paths with whitespace', () => {
    assert.equal(mention('/ws/app/src/a.md', '/ws/app/'), '@src/a.md');
    assert.equal(mention('/ws/app2/a.md', '/ws/app'), '@/ws/app2/a.md');
    assert.equal(mention('/ws/app', '/ws/app'), '@/ws/app');
    assert.equal(mention('/ws/app/my docs/a.md', '/ws/app'), '@"my docs/a.md"');
    assert.equal(mention('/tmp/a"b c.md', undefined), '@"/tmp/a\\"b c.md"');
    assert.equal(mention('/tmp/session/a.md', undefined), '@/tmp/session/a.md');
  });

  // 잡는 결함: opencode에 그림을 `@경로`로 넣어 첨부되지 않거나(그림의 절대 경로만 붙여넣어야 받는다), 글 파일이나 다른
  // 하니스의 그림까지 붙여넣기로 바꾼다.
  it('pastes only images for opencode, by absolute path', () => {
    const img = '/ws/app/my shot.PNG';
    assert.equal(insertion(img, '/ws/app', 'opencode'), '\x1b[200~/ws/app/my shot.PNG\x1b[201~');
    assert.equal(insertion('/ws/app/a.md', '/ws/app', 'opencode'), '@a.md ');
    assert.equal(insertion(img, '/ws/app', 'claude'), '@"my shot.PNG" ');
  });

  // 잡는 결함: codex에 그림을 `@경로`로 넣어 그림이 첨부되지 않는다(codex는 붙여넣은 그림 경로만 그림으로 받는다). 글 파일까지
  // 붙여넣기로 바꾸거나, 폴더 이름이 그림 확장자라고 붙여넣기로 바꾸면 이 시험이 잡는다.
  it('pastes codex images as a double-quoted absolute path, and leaves other files and folders as mentions', () => {
    const img = '/ws/app/my shot.PNG';
    assert.equal(insertion(img, '/ws/app', 'codex'), '\x1b[200~"/ws/app/my shot.PNG"\x1b[201~');
    assert.equal(insertion('/ws/app/a.md', '/ws/app', 'codex'), '@a.md ');
    assert.equal(insertion('/ws/app/a.png', '/ws/app', 'codex', true), '@a.png ');
  });

  // 잡는 결함: codex 큰따옴표 안의 `"`와 `\`를 가리지 않아 경로가 중간에서 끊기고 그림이 글로 들어간다(실측: `\`로 가리지 않은
  // `"`가 든 그림은 그림으로 받지 않았다).
  it('escapes double quotes and backslashes inside the codex quoted path', () => {
    assert.equal(insertion('/ws/a"b\\c.png', '/ws', 'codex'), '\x1b[200~"/ws/a\\"b\\\\c.png"\x1b[201~');
  });
});
