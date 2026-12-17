// 파일 패널 줄의 git 표시 계산: 색 종류, 폴더로 올리기, 경로 맞추기.
import { describe, expect, it } from 'vitest';
import type { Change, GitStatus } from './api';
import { absOf, buildMarks, classOf } from './marks';

const status = (staged: Change[], changes: Change[], root = '/repo'): GitStatus => ({
  root,
  branch: { head: 'main', oid: 'abc', upstream: null, ahead: 0, behind: 0 },
  staged,
  changes,
  operation: null,
  conflicts: 0,
});
const ch = (path: string, s: Change['status']): Change => ({ path, status: s });

describe('git marks for the file tree', () => {
  it('maps statuses to the four colors', () => {
    expect(['M', 'R', 'C', 'T'].map((s) => classOf(s as Change['status']))).toEqual(['m', 'm', 'm', 'm']);
    expect(['A', 'U'].map((s) => classOf(s as Change['status']))).toEqual(['u', 'u']);
    expect(classOf('D')).toBe('d');
    expect(classOf('!')).toBe('x');
  });

  // 잡는 결함: 폴더를 접어 두면 안에 고친 파일이 있는지 알 수 없다(VS Code는 폴더 이름을 칠한다). 폴더에는 글자가 없다.
  it('colors every folder above a change without a letter, but not the root itself', () => {
    const m = buildMarks('/repo', status([], [ch('a/b/c.rs', 'M')]));
    expect(m.get('/repo/a/b/c.rs')).toEqual({ cls: 'm', letter: 'M' });
    expect(m.get('/repo/a/b')).toEqual({ cls: 'm', letter: null });
    expect(m.get('/repo/a')).toEqual({ cls: 'm', letter: null });
    expect(m.has('/repo')).toBe(false);
  });

  // 잡는 결함: 지운 파일은 디스크에 없어 줄이 없는데 폴더까지 빨갛게 칠하면 멀쩡한 폴더가 이상해 보인다.
  it('does not paint folders for deleted files', () => {
    const m = buildMarks('/repo', status([], [ch('gone/x.rs', 'D')]));
    expect(m.get('/repo/gone/x.rs')?.cls).toBe('d');
    expect(m.has('/repo/gone')).toBe(false);
  });

  it('takes the most prominent mark when a file or folder has several, conflicts first', () => {
    const m = buildMarks('/repo', status([ch('d/a.rs', 'A')], [ch('d/a.rs', 'M'), ch('d/b.rs', '!'), ch('d/c.rs', 'U')]));
    expect(m.get('/repo/d/a.rs')).toEqual({ cls: 'm', letter: 'M' });
    expect(m.get('/repo/d')).toEqual({ cls: 'x', letter: null });
  });

  // 잡는 결함: 파일 패널의 뿌리가 저장소의 하위 폴더일 때 경로가 어긋나 엉뚱한 줄이 칠해진다.
  it('lines up git paths with a tree root that is a sub folder of the repository', () => {
    expect(absOf('/repo/pkg', '/repo', 'pkg/src/a.rs')).toBe('/repo/pkg/src/a.rs');
    expect(absOf('/repo/pkg', '/repo', 'other/b.rs')).toBeNull();
    expect(absOf('/repo', '/repo', 'a.rs')).toBe('/repo/a.rs');
    const m = buildMarks('/repo/pkg', status([], [ch('pkg/src/a.rs', 'M'), ch('other/b.rs', 'M')], '/repo'));
    expect([...m.keys()].sort()).toEqual(['/repo/pkg/src', '/repo/pkg/src/a.rs']);
  });
});
