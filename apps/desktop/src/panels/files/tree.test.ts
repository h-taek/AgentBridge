// 기대값 출처: 목업 01 오른쪽 트리(합친 폴더 `crates/core/src/pty`, 안내선 위치 19 + 단 × 14px, 맨 안쪽 열린 폴더의 선만 `in`)와
// VS Code 탐색기(상대 경로 복사는 뿌리가 여럿이면 뿌리 폴더 이름부터).
import { describe, expect, it } from 'vitest';
import type { FsEntry } from './api';
import { affected, flatten, forget, relativePath, type EntryRow, type TreeData } from './tree';

const dir = (path: string): FsEntry => ({ name: path.slice(path.lastIndexOf('/') + 1), path, isDir: true, isSymlink: false });
const file = (path: string): FsEntry => ({ ...dir(path), isDir: false });

describe('tree rows', () => {
  // 잡는 결함: 폴더 하나뿐인 폴더를 합친 줄이 바깥 폴더를 가리켜 펼치기·새 파일·이름 바꾸기가 엉뚱한 폴더에 걸린다. 안쪽 줄의
  // 들여쓰기 단이나 안내선 자리가 어긋난다.
  it('compacts single-folder chains and draws guides for the innermost open folder', () => {
    const data: TreeData = {
      children: {
        '/r': [file('/r/z.md'), dir('/r/crates')],
        '/r/crates': [dir('/r/crates/core')],
        '/r/crates/core': [dir('/r/crates/core/src')],
        '/r/crates/core/src': [file('/r/crates/core/src/b.rs'), dir('/r/crates/core/src/pty')],
        '/r/crates/core/src/pty': [file('/r/crates/core/src/pty/host.rs')],
      },
      expanded: { '/r': true, '/r/crates/core/src': true, '/r/crates/core/src/pty': true },
    };
    const rows = flatten(data, ['/r']).filter((r): r is EntryRow => r.kind === 'entry');
    expect(rows.map((r) => [r.label, r.depth])).toEqual([
      ['crates/core/src', 1],
      ['pty', 2],
      ['host.rs', 3],
      ['b.rs', 2],
      ['z.md', 1],
    ]);
    expect(rows[0].path).toBe('/r/crates/core/src');
    expect(rows[2].guides).toEqual([
      { left: 33, inner: false },
      { left: 47, inner: true },
    ]);
    expect(rows[3].guides).toEqual([{ left: 33, inner: false }]);
  });

  // 잡는 결함: 감시 알림 뒤 읽어 둔 폴더를 다시 읽지 않아 트리가 디스크와 어긋나거나, 지운 폴더의 목록·펼침이 남아 같은 이름으로
  // 다시 만들면 옛 내용이 펼쳐진다.
  it('reloads the loaded parent of a change and forgets removed folders', () => {
    const data: TreeData = {
      children: { '/r': [dir('/r/a')], '/r/a': [dir('/r/a/b')], '/r/a/b': [] },
      expanded: { '/r': true, '/r/a': true, '/r/a/b': true },
    };
    const { reload, removed } = affected(data, {
      workspacePath: '/r',
      changes: [
        { path: '/r/a', kind: 'remove' },
        { path: '/r/x/new.txt', kind: 'create' },
      ],
    });
    expect([...reload]).toEqual(['/r']);
    forget(data, removed);
    expect(Object.keys(data.children)).toEqual(['/r']);
    expect(Object.keys(data.expanded)).toEqual(['/r']);
  });

  // 잡는 결함: 상대 경로 복사가 뿌리가 여럿인 작업 공간에서 어느 뿌리의 파일인지 빠뜨리거나, 하나일 때 뿌리 이름을 붙인다.
  it('copies relative paths with the root name only when there are several roots', () => {
    expect(relativePath('/u/repo/src/a.ts', '/u/repo', 1)).toBe('src/a.ts');
    expect(relativePath('/u/repo/src/a.ts', '/u/repo', 2)).toBe('repo/src/a.ts');
  });
});
