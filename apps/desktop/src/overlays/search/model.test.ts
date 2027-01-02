import { keyCaps } from '../../commands/registry';
// 검색 창 규칙(spec/02 6.4절, 대조 장부 210~220). 기대값은 spec 문장과 손으로 구한 값이다.
import { describe, expect, it } from 'vitest';
import type { SearchConversationHit, SessionListItem } from '@ergane/ui/protocol';
import type { Command } from '../../commands/registry';
import type { FsEntry } from '../../panels/files/api';
import {
  commandRows,
  splitRecent,
  conversationRows,
  fileRows,
  flatten,
  highlight,
  parseInput,
  pathRows,
  pathTarget,
  sessionRows,
  tildeDir,
  type Row,
  type WorkspaceInfo,
} from './model';

const ws: WorkspaceInfo[] = [
  { path: '/w/a', workspaceId: 'wa', title: '01_Ergane' },
  { path: '/w/b', workspaceId: 'wb', title: 'Sample' },
];

const item = (sessionId: string, extra: Partial<SessionListItem> = {}): SessionListItem => ({
  sessionId,
  model: 'claude',
  modelSessionId: null,
  createdAt: '2026-12-01T00:00:00Z',
  closedAt: null,
  running: true,
  activity: 'idle',
  cwd: '/w/a',
  viewers: 0,
  ...extra,
});

describe('parseInput', () => {
  // 잡는 결함: '>'로 시작해도 일반 검색으로 처리되어 세션·대화·파일이 섞여 나온다(장부 211). '$'로 시작해도 경로로 열리지 않거나,
  // 맨 앞이 아닌 '$'(`$HOME`을 찾는 글)까지 경로로 읽는다.
  it("treats only a leading '>' as commands-only and only a leading '$' as a path", () => {
    expect(parseInput('>새 터미널')).toEqual({ commandsOnly: true, text: '새 터미널', path: null });
    expect(parseInput('>')).toEqual({ commandsOnly: true, text: '', path: null });
    expect(parseInput('  pty ')).toEqual({ commandsOnly: false, text: 'pty', path: null });
    expect(parseInput('a > b')).toEqual({ commandsOnly: false, text: 'a > b', path: null });
    expect(parseInput('$~/a')).toEqual({ commandsOnly: false, text: '', path: '~/a' });
    expect(parseInput(' $HOME')).toEqual({ commandsOnly: false, text: '$HOME', path: null });
  });
});

describe('highlight', () => {
  // 잡는 결함: 대소문자를 가려 'PTY'를 못 강조하거나, 찾는 글의 '.'가 정규식으로 해석되어 'axb'까지 강조한다.
  it('marks case-insensitive literal matches only', () => {
    expect(highlight('Refactor PTY host', 'pty')).toEqual([
      { text: 'Refactor ', hit: false },
      { text: 'PTY', hit: true },
      { text: ' host', hit: false },
    ]);
    expect(highlight('a.b axb', 'a.b').filter((p) => p.hit)).toHaveLength(1);
    expect(highlight('크기 바뀜 재현', '바뀜')[1]).toEqual({ text: '바뀜', hit: true });
    expect(highlight('abc', '')).toEqual([{ text: 'abc', hit: false }]);
  });
});

describe('sessionRows', () => {
  // 잡는 결함: 한 워크스페이스만 찾거나, 셸 세션이 섞이거나, 오래된 세션이 위에 온다. 줄 모양은 이름 / 워크스페이스 / 마지막 활동(장부 212·217·218).
  it('searches titles in every open workspace, newest activity first, without shell sessions', () => {
    const rows = sessionRows(
      ws,
      {
        '/w/a': [
          item('s1', { title: 'refactor pty', lastChattedAt: '2026-12-10T00:00:00Z' }),
          item('shell', { title: 'pty shell', model: null }),
          item('s9', { title: 'other', lastChattedAt: '2026-12-16T00:00:00Z' }),
        ],
        '/w/b': [item('s2', { title: 'PTY 크기 바뀜 재현', lastChattedAt: '2026-12-15T00:00:00Z' })],
      },
      'pty',
    );
    expect(rows.map((r) => [r.target, r.title, r.sub, r.when])).toEqual([
      [{ kind: 'session', sessionId: 's2' }, 'PTY 크기 바뀜 재현', 'Sample', '2026-12-15T00:00:00Z'],
      [{ kind: 'session', sessionId: 's1' }, 'refactor pty', '01_Ergane', '2026-12-10T00:00:00Z'],
    ]);
  });
});

describe('conversationRows', () => {
  const hit = (extra: Partial<SearchConversationHit>): SearchConversationHit => ({
    source: 'turn',
    workspaceId: 'wa',
    title: '01_Ergane',
    excerpt: '… pty …',
    updatedAt: '2026-12-10T00:00:00Z',
    ...extra,
  });

  // 잡는 결함: 원문 턴이 컨텍스트 화면으로 가거나, 요약·스냅샷이 엉뚱한 워크스페이스·문서로 간다(장부 219).
  it('opens a turn in its session and a summary or snapshot in the context screen of its workspace', () => {
    const rows = conversationRows(
      [
        hit({ source: 'turn', sessionId: 's1', turnId: 't1', title: 'refactor pty' }),
        hit({ source: 'ir', workspaceId: 'wb' }),
        hit({ source: 'snapshot', snapshotName: '2026-12-01.jsonl' }),
      ],
      ws,
    );
    expect(rows.map((r) => r.target)).toEqual([
      { kind: 'session', sessionId: 's1' },
      { kind: 'context', workspacePath: '/w/b', doc: { kind: 'summary' } },
      { kind: 'context', workspacePath: '/w/a', doc: { kind: 'snapshot', name: '2026-12-01.jsonl' } },
    ]);
    expect(rows[0]).toMatchObject({ title: 'refactor pty', sub: '… pty …', when: '2026-12-10T00:00:00Z' });
  });

  // 잡는 결함: 열 곳을 모르는 결과(닫힌 워크스페이스의 요약, 세션 id 없는 턴)가 눌러도 아무 일 없는 줄로 남는다.
  it('drops hits that have nowhere to open', () => {
    expect(
      conversationRows([hit({ source: 'ir', workspaceId: 'gone' }), hit({ source: 'turn' })], ws),
    ).toEqual([]);
  });
});

describe('fileRows', () => {
  // 잡는 결함: 경로가 뿌리 폴더 이름이 아니라 절대 경로로 보이거나, 제목이 경로 전체가 된다(장부 214·217).
  it('shows the file name over the root-relative path and opens the absolute path', () => {
    const [row] = fileRows([{ path: '/w/a/crates/core/src/pty/host.rs', root: '/w/a', relative: '01_Ergane/crates/core/src/pty/host.rs' }]);
    expect(row).toMatchObject({
      title: 'host.rs',
      sub: '01_Ergane/crates/core/src/pty/host.rs',
      target: { kind: 'file', path: '/w/a/crates/core/src/pty/host.rs' },
    });
  });
});

describe('fileRows with nested roots', () => {
  // 잡는 결함: 하위 폴더를 추가 뿌리로 등록하면 같은 파일이 두 줄로 나와 줄 key가 겹쳐 ↑↓가 그 줄에서 멈춘다.
  it('merges the same file found under two roots into one row with unique keys', () => {
    const rows = fileRows([
      { path: '/w/a/src/x.rs', root: '/w/a', relative: 'a/src/x.rs' },
      { path: '/w/a/src/x.rs', root: '/w/a/src', relative: 'src/x.rs' },
      { path: '/w/a/src/y.rs', root: '/w/a', relative: 'a/src/y.rs' },
    ]);
    expect(rows.map((r) => r.sub)).toEqual(['a/src/x.rs', 'a/src/y.rs']);
    expect(new Set(rows.map((r) => r.key)).size).toBe(rows.length);
  });
});

describe('commandRows', () => {
  const tr = (k: string) => ({ 'a.t': '새 터미널 탭', 'a.d': '초점 칸에 zsh를 연다', 'b.t': '설정', 'b.d': '설정을 연다', 'c.t': '검색', 'c.d': '찾기' })[k] ?? k;
  const cmd = (id: string, extra: Partial<Command> = {}): Command => ({ id, titleKey: `${id}.t`, descKey: `${id}.d`, run: () => {}, ...extra });
  const all = [cmd('a', { keybinding: 'Ctrl+`' }), cmd('b', { when: () => false }), cmd('c')];

  // 잡는 결함: 지금 못 쓰는(when 거짓) 명령이 목록에 나와 눌러도 안 되거나, 이름이 아니라 하는 일에 있는 글은 못 찾거나,
  // 검색 창이 자기를 여는 명령을 목록에 넣는다. 단축키는 키마다 나눠 보인다(장부 216·218).
  it('lists usable commands matched by title or description, without the search command itself', () => {
    expect(commandRows(all, 'zsh', tr, 'c').map((r) => [r.title, r.keys])).toEqual([['새 터미널 탭', ['⌃', '`']]]);
    expect(commandRows(all, '', tr, 'c').map((r) => r.target)).toEqual([{ kind: 'command', id: 'a' }]);
    expect(commandRows(all, '설정', tr, 'c')).toEqual([]);
  });

  // 잡는 결함: 한국어 화면에서 VS Code에서 익은 영어 이름('reload')으로 명령을 찾지 못한다. 보이는 이름은 한국어 그대로다.
  it('also finds commands by their English title and shows the current-language title', () => {
    const en = (k: string) => ({ 'a.t': 'New Terminal', 'c.t': 'Search' })[k] ?? k;
    expect(commandRows(all, 'terminal', tr, 'c', en).map((r) => r.title)).toEqual(['새 터미널 탭']);
    expect(commandRows(all, 'terminal', tr, 'c')).toEqual([]);
  });

  // 잡는 결함: ⌘⇧P를 다시 열면 방금 실행한 명령을 또 찾아야 한다. 최근 것이 맨 위에 최근 순으로 3개까지 오고, 아래 명령 묶음에
  // 겹쳐 나오지 않으며, 지금 못 쓰거나 찾는 글에 안 맞는 명령은 최근 묶음에도 없다.
  it('puts up to three recently run commands first, most recent first, without repeating them below', () => {
    const many = ['a', 'c', 'd', 'e', 'f'].map((id) => cmd(id));
    const rows = commandRows(many, '', tr, 'x');
    const r = splitRecent(rows, ['e', 'b', 'a', 'f', 'd']);
    expect(r.recent.map((x) => [x.key, x.group])).toEqual([
      ['command:e', 'recent'],
      ['command:a', 'recent'],
      ['command:f', 'recent'],
    ]);
    expect(r.commands.map((x) => x.key)).toEqual(['command:c', 'command:d']);
    expect(splitRecent(commandRows(many, 'zsh', tr, 'x'), ['e', 'a']).recent.map((x) => x.key)).toEqual(['command:a']);
  });

  it('splits modifier symbols one by one', () => {
    expect(keyCaps('Shift+Cmd+W')).toEqual(['⇧', '⌘', 'W']);
  });
});

describe('flatten', () => {
  // 잡는 결함: ↑↓가 화면에 보이는 순서(세션 · 대화 · 파일 · 명령)와 다르게 움직인다.
  it('orders groups sessions, conversations, files, commands', () => {
    const r = (key: string) => ({ key }) as Row;
    expect(
      flatten({ commands: [r('c')], recent: [r('r')], files: [r('f')], conversations: [r('v')], sessions: [r('s')], path: [] }).map((x) => x.key),
    ).toEqual(['s', 'v', 'f', 'r', 'c']);
  });
});

describe('pathTarget', () => {
  // 잡는 결함: 상대 경로를 뿌리 기준으로 읽거나, '..'이 남아 백엔드가 거절해(절대 경로에 '..' 금지) 있는 폴더가 '없음'이 된다.
  it('reads a bare path from the home folder and resolves . and ..', () => {
    const at = (typed: string) => pathTarget(typed, '/Users/me');
    expect(at('')).toEqual({ dir: '/Users/me/', name: '' });
    expect(at('Downloads/re')).toEqual({ dir: '/Users/me/Downloads/', name: 're' });
    expect(at('~/.')).toEqual({ dir: '/Users/me/', name: '.' });
    expect(at('~/a/../b/./c')).toEqual({ dir: '/Users/me/b/', name: 'c' });
    expect(at('/tmp/..')).toEqual({ dir: '/', name: '' });
  });

  // 잡는 결함: 이름이 홈 폴더로 시작하는 다른 폴더(/Users/meg)를 '~g'로 줄여, 그 안의 폴더를 고르면 없는 경로가 입력 칸에 들어간다.
  it('shortens only what is inside the home folder', () => {
    expect(tildeDir('/Users/me/Downloads/', '/Users/me')).toBe('~/Downloads/');
    expect(tildeDir('/Users/meg/', '/Users/me')).toBe('/Users/meg/');
  });
});

describe('pathRows', () => {
  const entry = (name: string, isDir = false): FsEntry => ({ name, path: `/d/${name}`, isDir, isSymlink: false });
  const titles = (entries: FsEntry[], name: string) => pathRows(entries, name, '/d/', '/d/').map((r) => r.title);

  // 잡는 결함: 풀어 쓴 한글(NFD) 파일 이름이나 대소문자가 다른 이름이 친 글과 안 맞아 '없음'이 된다. 숨은 파일이 늘 섞이거나
  // '.'을 쳐도 안 나온다.
  it('matches by name prefix across Hangul forms and letter case, hiding dot files until typed', () => {
    const list = [entry('보고서.txt'.normalize('NFD')), entry('Report.pdf'), entry('.env')];
    expect(titles(list, '보고')).toEqual(['보고서.txt']);
    expect(titles(list, 'rep')).toEqual(['Report.pdf']);
    expect(titles(list, '').sort()).toEqual(['Report.pdf', '보고서.txt']);
    expect(titles(list, '.')).toEqual(['.env']);
  });

  // 잡는 결함: 이름을 끝까지 쳤는데 같은 앞머리의 폴더가 위에 와서 ↵가 다른 곳으로 들어간다. 폴더를 골라도 그 안의 경로가 안 된다.
  it('puts the exactly named item first, then folders, and a folder row becomes the path inside it', () => {
    const rows = pathRows([entry('log'), entry('logs', true), entry('loa')], 'log', '/d/', '~/x/');
    expect(rows.map((r) => [r.title, r.target])).toEqual([
      ['log', { kind: 'file', path: '/d/log' }],
      ['logs', { kind: 'folder', input: '$~/x/logs/' }],
    ]);
    expect(titles([entry('a.txt'), entry('b', true)], '')).toEqual(['b', 'a.txt']);
  });
});
