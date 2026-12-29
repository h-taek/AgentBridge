// @vitest-environment node
// 파일 트리 아이콘 고르기(fileIcon.ts). 기대값은 apps/desktop/vendor/symbols/symbol-icon-theme.json을 직접 읽은 값이다.
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { fileIconId, fileIconUrl } from './fileIcon';

const theme = JSON.parse(readFileSync(new URL('../../../vendor/symbols/symbol-icon-theme.json', import.meta.url), 'utf8')) as {
  fileNames: Record<string, string>;
  fileExtensions: Record<string, string>;
  folderNames: Record<string, string>;
};

describe('fileIconId', () => {
  // 잡는 결함: 확장자를 파일 이름보다 먼저 보거나(package.json이 json 아이콘), 짧은 확장자를 먼저 보거나(.d.ts가 ts 아이콘),
  // 대소문자를 맞추지 않아(Dockerfile, 대응표 키 CLAUDE.md) 아이콘이 다르게 나오거나, 모르는 이름·정의 없는 id를 가리키는 확장자(less)에
  // 기본값이 나오지 않는다.
  it.each([
    ['package.json', false, 'node'],
    ['index.d.ts', false, 'ts-types'],
    ['Dockerfile', false, 'docker'],
    ['claude.md', false, 'claude'],
    ['notes.zzz', false, 'document'],
    ['site.less', false, 'document'],
    ['SRC', true, 'folder-orange-code'],
    ['whatever', true, 'folder'],
  ])('%s (dir %s) → %s', (name, isDir, id) => {
    expect(fileIconId(name, isDir)).toBe(id);
  });

  // 잡는 결함: 대응표의 아이콘 경로가 번들 주소로 풀리지 않아 그 종류의 줄에 깨진 그림이 나온다.
  it('resolves every mapped icon to a bundled file', () => {
    const names: [string, boolean][] = [
      ...Object.keys(theme.fileNames).map((n): [string, boolean] => [n, false]),
      ...Object.keys(theme.fileExtensions).map((e): [string, boolean] => [`x.${e}`, false]),
      ...Object.keys(theme.folderNames).map((n): [string, boolean] => [n, true]),
      ['', false],
      ['', true],
    ];
    expect(names.filter(([n, d]) => !fileIconUrl(n, d))).toEqual([]);
  });
});
