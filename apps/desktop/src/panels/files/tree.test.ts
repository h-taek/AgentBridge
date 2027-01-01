// 기대값 출처: 목업 01 오른쪽 트리(합친 폴더 `crates/core/src/pty`, 안내선 위치 23 + 단 × 8px, 맨 안쪽 열린 폴더의 선만 `in`)와
// VS Code 탐색기(상대 경로 복사는 뿌리가 여럿이면 뿌리 폴더 이름부터).
import { describe, expect, it } from 'vitest';
import type { FsEntry } from './api';
import { affected, flatten, forget, placeOf, relativePath, rescanPlan, visibleRange, type EntryRow, type TreeData } from './tree';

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
      expanded: {
        '/r': true,
        '/r/crates': true,
        '/r/crates/core': true,
        '/r/crates/core/src': true,
        '/r/crates/core/src/pty': true,
      },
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
      { left: 31, inner: false },
      { left: 39, inner: true },
    ]);
    expect(rows[3].guides).toEqual([{ left: 31, inner: false }]);
  });

  // 잡는 결함: 섹션에 넣은 항목이 원래 자리에도 보이거나 어디에도 안 보인다. 디스크에 없는 항목이 줄로 보인다. 섹션이 프로젝트
  // 폴더와 더한 폴더 사이에 오지 않는다. 기대값 출처: spec/02 6.1절.
  it('shows section items once, in their section, between the project and added folders', () => {
    const data: TreeData = {
      children: {
        '/r': [dir('/r/docs'), dir('/r/src'), file('/r/z.md')],
        '/r/docs': [dir('/r/docs/plan')],
        '/r/docs/plan': [file('/r/docs/plan/p.md')],
        '/x': [file('/x/in.ts'), file('/x/other.ts')],
      },
      expanded: { '/r': true, '/x': true, '/r/docs': true, '/r/docs/plan': true },
    };
    const sections = [
      { name: 'A', items: ['/r/docs', '/x/in.ts', '/r/gone.md'] },
      { name: 'B', items: ['/r/docs/plan'] },
      { name: 'C', items: [] },
    ];
    const rows = flatten(data, ['/r', '/x'], null, false, sections);
    expect(rows.map((r) => (r.kind === 'entry' ? `${r.depth} ${r.label}` : r.kind === 'root' ? r.path : `# ${r.name}`))).toEqual([
      ...['/r', '1 src', '1 z.md'],
      ...['# A', '1 docs', '1 in.ts'],
      ...['# B', '1 plan', '2 p.md'],
      '# C',
      ...['/x', '1 other.ts'],
    ]);
  });

  // 잡는 결함: 섹션에 넣은 항목 옆에 적는 곳이 틀려 같은 이름의 파일을 가리지 못한다. 기대값 출처: spec/02 6.1절.
  it('names where a section item lives', () => {
    const at = (path: string) => placeOf(path, ['/me/p', '/me/x'], '/me');
    expect([at('/me/p/a.md'), at('/me/p/docs/plan/a.md'), at('/me/x/src/a.ts'), at('/me/etc/a.md')]).toEqual(['', 'docs/plan', 'x', '~/etc']);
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

describe('tree rows while editing and on watch notices', () => {
  // 잡는 결함: 한 줄로 합친 폴더 가운데에 새 파일을 만들거나 그 폴더 이름을 바꾸면 입력 칸을 붙일 줄이 없어 입력이 사라진다.
  it('keeps the folder being edited as its own row inside a compacted chain', () => {
    const data: TreeData = {
      children: {
        '/r': [dir('/r/crates')],
        '/r/crates': [dir('/r/crates/core')],
        '/r/crates/core': [dir('/r/crates/core/src')],
        '/r/crates/core/src': [],
      },
      expanded: { '/r': true, '/r/crates/core': true, '/r/crates/core/src': true },
    };
    const rows = flatten(data, ['/r'], '/r/crates/core').filter((r): r is EntryRow => r.kind === 'entry');
    expect(rows.map((r) => [r.path, r.label, r.depth])).toEqual([
      ['/r/crates/core', 'crates/core', 1],
      ['/r/crates/core/src', 'src', 2],
    ]);
  });

  // 잡는 결함: 파일 내용만 바뀌어도(편집기 1초 자동 저장, 원자 저장의 바꿔 넣기·임시 파일) 부모 폴더를 다시 읽어 큰 폴더가
  // 저장마다 다시 그려진다. 목록이 실제로 바뀐 변경은 다시 읽는다.
  it('reloads a parent only when its listing changes', () => {
    const data: TreeData = { children: { '/r': [file('/r/a.ts')] }, expanded: { '/r': true } };
    const plan = (path: string, kind: 'create' | 'modify' | 'remove') =>
      [...affected(data, { workspacePath: '/r', changes: [{ path, kind }] }).reload];
    expect(plan('/r/a.ts', 'modify')).toEqual([]);
    expect(plan('/r/a.ts', 'create')).toEqual([]);
    expect(plan('/r/.a.ts.1-0.abtmp', 'remove')).toEqual([]);
    expect(plan('/r/b.ts', 'create')).toEqual(['/r']);
    expect(plan('/r/a.ts', 'remove')).toEqual(['/r']);
  });

  // 잡는 결함: 같은 이름의 파일을 지우고 폴더를 만든(또는 그 반대) 교체를 자기 원자 저장으로 보아 줄이 파일 모양으로 남는다.
  it('reloads a parent when a listed name comes back as the other kind', () => {
    const data: TreeData = { children: { '/r': [file('/r/a')] }, expanded: { '/r': true } };
    const changes = [{ path: '/r/a', kind: 'create' as const, isDir: true }];
    expect([...affected(data, { workspacePath: '/r', changes }).reload]).toEqual(['/r']);
  });

  // 잡는 결함: 폴더가 같은 이름의 파일로 바뀌어도 그 폴더 아래의 읽어 둔 목록·펼침이 남아, 다시 폴더가 되면 옛 내용이 펼쳐진다.
  it('forgets what was under a path that changed kind', () => {
    const data: TreeData = {
      children: { '/r': [dir('/r/a')], '/r/a': [file('/r/a/x')] },
      expanded: { '/r': true, '/r/a': true },
    };
    const changes = [{ path: '/r/a', kind: 'create' as const, isDir: false }];
    expect(affected(data, { workspacePath: '/r', changes }).replaced).toEqual(['/r/a']);
  });

  // 잡는 결함: 이름을 고치는 중에 위 폴더가 접히면(키보드 ←, 다른 줄 클릭) 입력 칸이 있는 줄이 사라진다.
  it('keeps the edited row shown while an ancestor is collapsed', () => {
    const data: TreeData = {
      children: { '/r': [dir('/r/a')], '/r/a': [file('/r/a/b.txt')] },
      expanded: { '/r': true },
    };
    const rows = flatten(data, ['/r'], '/r/a/b.txt').filter((r): r is EntryRow => r.kind === 'entry');
    expect(rows.map((r) => r.path)).toEqual(['/r/a', '/r/a/b.txt']);
  });

  // 잡는 결함: 감시가 넘쳐 '다시 읽어라'가 와도 펼친 폴더를 다시 읽지 않거나, 접힌 폴더의 옛 목록을 남겨 펼칠 때 어긋난 목록을
  // 보인다. 다른 뿌리는 건드린다.
  it('rescans the expanded folders under a rescanned folder and drops the rest', () => {
    const data: TreeData = {
      children: { '/r': [], '/r/a': [], '/r/b': [], '/s': [] },
      expanded: { '/r': true, '/r/a': true, '/s': true },
    };
    const { reload, drop } = rescanPlan(data, ['/r']);
    expect(reload.sort()).toEqual(['/r', '/r/a']);
    expect(drop).toEqual(['/r/b']);
  });

  // 잡는 결함: 보이는 줄만 그릴 때 화면 위·아래 끝에 걸친 줄을 빠뜨려 빈 띠가 보인다.
  it('draws every row that overlaps the viewport', () => {
    const heights = [30, 24, 24, 24, 24];
    // 줄 위치: 0–30, 30–54, 54–78, 78–102, 102–126.
    expect(visibleRange(heights, 40, 30)).toEqual([1, 3]);
    expect(visibleRange(heights, 0, 30)).toEqual([0, 1]);
  });
});
