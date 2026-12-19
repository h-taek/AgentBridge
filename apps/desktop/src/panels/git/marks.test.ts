// 파일 패널 줄의 git 표시 계산: 색 종류, 폴더로 올리기, 경로 맞추기.
import { describe, expect, it } from 'vitest';
import type { Change, GitStatus } from './api';
import { absOf, buildIgnored, buildMarks, classOf, ignoredIn } from './marks';

const status = (staged: Change[], changes: Change[], prefix = ''): GitStatus => ({
  root: '/repo',
  prefix,
  branch: { head: 'main', oid: 'abc', upstream: null, ahead: 0, behind: 0 },
  staged,
  changes,
  operation: null,
  conflicts: 0,
  ignored: [],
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
    expect(absOf('/repo/pkg', 'pkg/', 'pkg/src/a.rs')).toBe('/repo/pkg/src/a.rs');
    expect(absOf('/repo/pkg', 'pkg/', 'other/b.rs')).toBeNull();
    expect(absOf('/repo', '', 'a.rs')).toBe('/repo/a.rs');
    const m = buildMarks('/repo/pkg', status([], [ch('pkg/src/a.rs', 'M'), ch('other/b.rs', 'M')], 'pkg/'));
    expect([...m.keys()].sort()).toEqual(['/repo/pkg/src', '/repo/pkg/src/a.rs']);
  });

  // 잡는 결함: 뿌리가 저장소 하위 폴더를 가리키는 링크 경로(`/links/pkg` → `/repo/pkg`)면 저장소 맨 위와 글자가 안 닿아 뿌리를
  // 저장소 맨 위로 잘못 보고 `/links/pkg/pkg/src/a.rs` 같은 없는 경로에 표시를 단다. git이 잰 접두사로 맞춘다.
  it('lines up git paths for a root that is a link to a sub folder of the repository', () => {
    const m = buildMarks('/links/pkg', status([], [ch('pkg/src/a.rs', 'M'), ch('other/b.rs', 'M')], 'pkg/'));
    expect([...m.keys()].sort()).toEqual(['/links/pkg/src', '/links/pkg/src/a.rs']);
  });
});

describe('git-ignored paths for the file tree', () => {
  // 잡는 결함: 무시된 폴더 안의 파일이 흐려지지 않거나, 이름이 앞부분만 같은 형제 폴더(target2)까지 흐려지거나, 하위 폴더를 뿌리로
  // 연 작업 공간에서 저장소 맨 위 기준 경로를 그대로 붙여 엉뚱한 줄이 흐려진다.
  it('dims an ignored folder with everything under it, matching whole names and the opened subfolder', () => {
    const top = buildIgnored('/repo', { ...status([], []), ignored: ['target/', '.env'] });
    expect(ignoredIn(top, '/repo/target')).toBe(true);
    expect(ignoredIn(top, '/repo/target/debug/x')).toBe(true);
    expect(ignoredIn(top, '/repo/target2')).toBe(false);
    expect(ignoredIn(top, '/repo/.env')).toBe(true);
    const sub = buildIgnored('/work/pkg', { ...status([], []), prefix: 'pkg/', ignored: ['pkg/dist/', 'other/'] });
    expect(ignoredIn(sub, '/work/pkg/dist/a.js')).toBe(true);
    expect(sub.dirs).toEqual(['/work/pkg/dist']);
  });
});

