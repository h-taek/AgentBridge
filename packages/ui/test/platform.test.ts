import { describe, it } from 'node:test';
import { strict as assert } from 'node:assert';
import { readFileSync } from 'node:fs';
import { path, type Os } from '../src/platform/index.ts';

interface Case {
  os: Os;
  text: string;
  /** 안쪽 모양. null이면 절대 경로가 아니다. */
  read: string | null;
  parent: string | null;
  name: string;
  show: string;
}
const CASES: Case[] = JSON.parse(readFileSync(new URL('./fixtures/path-cases.json', import.meta.url), 'utf8'));

describe('platform path', () => {
  // 잡는 결함: 같은 윈도우 폴더가 글자가 달라 두 워크스페이스로 보이거나, 상위 폴더가 `/`나 `C:`가 된다. 표는
  // crates/platform/src/path/text.rs와 함께 읽는다.
  it('reads, splits and shows paths as the shared case table', () => {
    for (const c of CASES) {
      assert.equal(path.isAbsolute(c.text), c.read !== null, c.text);
      if (c.read === null) continue;
      assert.equal(path.read(c.text), c.read, c.text);
      assert.equal(path.parent(c.read), c.parent, c.text);
      assert.equal(path.name(c.read), c.name, c.text);
      assert.equal(path.show(c.read, c.os), c.show, c.text);
    }
  });

  // 잡는 결함: 이름 앞부분만 같은 형제 폴더(`/ws/app2`)나 폴더 자신을 안쪽으로 보고, 드라이브 뿌리의 파일을 밖으로 본다. 풀어 쓴
  // 한글로 온 경로를 다른 폴더로 본다.
  it('tells what is inside a folder', () => {
    assert.equal(path.relative('/ws/app/', '/ws/app/src/a.md'), 'src/a.md');
    assert.equal(path.relative('/ws/app', '/ws/app2/a.md'), '/ws/app2/a.md');
    assert.equal(path.isUnder('/ws/app', '/ws/app'), false);
    assert.equal(path.relative('C:/', 'C:/a.md'), 'a.md');
    assert.equal(path.relative('/', '/a.md'), 'a.md');
    assert.equal(path.relative('/ws/한글', `/ws/${'한글'.normalize('NFD')}/a.md`), 'a.md');
  });

  // 잡는 결함: 파일 주소의 드라이브 앞 `/`가 남아(`/C:/…`) 열지 못하거나, 네트워크 경로의 서버 이름을 잃는다.
  it('reads file urls', () => {
    assert.equal(path.fromFileUrl('file:///C:/a%20b/%ED%95%9C.md'), 'C:/a b/한.md');
    assert.equal(path.fromFileUrl('file:///Users/me/a%20b.md'), '/Users/me/a b.md');
    assert.equal(path.fromFileUrl('file://server/share/a.md'), '//server/share/a.md');
    assert.equal(path.fromFileUrl('https://example.com/a'), null);
  });
});
