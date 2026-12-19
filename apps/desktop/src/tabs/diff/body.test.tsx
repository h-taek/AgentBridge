// diff 탭 몸체: 출처별 읽기, 다시 읽기 조건, 줄 메모 보내기와 끝난 세션 거절. git·core·Tauri·감시는 가짜다.
import { createSignal } from 'solid-js';
import { render } from 'solid-js/web';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DiffSource } from '../../state/model';
import type { FsChanges } from '../../panels/files/api';

const m = vi.hoisted(() => ({
  invoke: vi.fn(),
  request: vi.fn(),
  toast: vi.fn(),
  popover: null as null | (() => unknown),
  gitListeners: new Set<(cwd: string) => void>(),
  listeners: new Set<(c: unknown) => void>(),
  state: { workspaces: [] as unknown[], sessions: {} as Record<string, unknown[]> },
}));

vi.mock('../../invoke', () => ({ call: m.invoke }));
vi.mock('../../core/client', () => ({
  request: m.request,
  on: () => () => undefined,
  onReady: () => () => undefined,
  onWorkspaces: () => () => undefined,
  setWorkspaces: async () => ({ workspaces: [] }),
}));
// 메뉴와 오버레이 틀은 진짜를 쓴다(메모 세션 고르기의 키보드 동작을 본다). 알림만 가짜다.
vi.mock('../../overlays', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../../overlays')>()),
  toast: m.toast,
}));
vi.mock('../../panels/git/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../../panels/git/api')>()),
  onGitChanged: (fn: (cwd: string) => void) => {
    m.gitListeners.add(fn);
    return () => m.gitListeners.delete(fn);
  },
}));
vi.mock('../../panels/files/api', () => ({
  onFsChanges: (fn: (c: FsChanges) => void) => {
    m.listeners.add(fn as (c: unknown) => void);
    return () => m.listeners.delete(fn as (c: unknown) => void);
  },
}));
vi.mock('../../state/store', () => ({
  state: m.state,
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

import { overlayState } from '../../overlays';
const { DiffBody } = await import('./Body');
const { OverlayHost } = await import('../../overlays/host');
/** 오버레이가 그려지는 자리. 메뉴는 열려 있을 때만 있다. */
let overlayLayer: HTMLDivElement;
let stopOverlays: () => void;
const overlayMenu = () => [...overlayLayer.querySelectorAll<HTMLElement>('.mn .it')].map((el) => ({ id: el.dataset.id!, textContent: el.textContent }));

const WS = '/ws';
const TAB = 'diff-1';
const session = (running: boolean) => ({
  sessionId: 's1',
  model: 'claude',
  running,
  activity: 'idle',
  title: 'refactor',
  cwd: WS,
});

let dispose: (() => void) | null = null;

function mount(data: DiffSource, ws = WS, initial = true) {
  const [visible, setVisible] = createSignal(initial);
  const host = document.createElement('div');
  document.body.append(host);
  m.state.workspaces = [
    {
      path: ws,
      workspaceId: 'w1',
      title: 'ws',
      focusGroupId: 'g',
      layout: { group: 'g' },
      groups: { g: { id: 'g', tabs: [{ id: TAB, kind: 'diff', title: 'a.ts', data }], activeTabId: TAB } },
    },
  ];
  dispose = render(() => <DiffBody tab={{ id: TAB, kind: 'diff', title: 'a.ts', data }} visible={visible()} focused />, host);
  return { host, setVisible };
}

const settle = async () => {
  for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
};
const emit = (c: FsChanges) => m.listeners.forEach((fn) => fn(c));
const click = (el: Element, init: MouseEventInit = {}) => el.dispatchEvent(new MouseEvent('click', { bubbles: true, ...init }));
const type = (el: HTMLTextAreaElement, text: string) => {
  el.value = text;
  el.dispatchEvent(new Event('input', { bubbles: true }));
};

const WORKTREE: DiffSource = { source: 'worktree', cwd: WS, path: 'a.ts' };

beforeEach(() => {
  overlayLayer = document.createElement('div');
  document.body.append(overlayLayer);
  stopOverlays = render(() => <OverlayHost />, overlayLayer);
  m.invoke.mockReset();
  m.request.mockReset();
  m.toast.mockReset();
  m.listeners.clear();
  m.gitListeners.clear();
  m.popover = null;
  m.state.sessions = { [WS]: [session(true)] };
});

afterEach(() => {
  // 앞 시험이 연 메뉴를 닫아 둔다(오버레이 상태는 모듈에 하나라 다음 시험으로 넘어가면 안 된다).
  overlayState.menu()?.resolve(null);
  stopOverlays();
  dispose?.();
  dispose = null;
  document.body.innerHTML = '';
});

describe('diff 탭 몸체', () => {
  it('작업 트리 출처는 저장소 기준 경로로 읽고 바뀐 줄을 그린다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\nb\n', new: 'a\nB\n' });
    const { host } = mount(WORKTREE);
    await settle();
    expect(m.invoke).toHaveBeenCalledWith('git_file_versions', { cwd: WS, path: 'a.ts', source: 'worktree', sha: null, force: false });
    expect(host.querySelectorAll('.dt-line.dt-del')).toHaveLength(1);
    expect(host.querySelectorAll('.dt-line.dt-add')).toHaveLength(1);
    expect(host.querySelector('.dt-hunk')?.textContent).toBe('@@ -1,2 +1,2 @@');
    // 목업 .fd > .fb > 묶음·줄 구조: 글꼴 규칙은 .dt-file에 걸린다.
    expect(host.querySelector('.dt-body > .dt-file > .dt-hunk')).not.toBeNull();
    expect(host.querySelector('.dt-file > .dt-line')).not.toBeNull();
  });

  it('커밋 출처는 sha를 함께 보낸다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'x\n', new: 'y\n' });
    mount({ source: 'commit', cwd: WS, path: 'a.ts', sha: 'abc123' });
    await settle();
    expect(m.invoke).toHaveBeenCalledWith('git_file_versions', { cwd: WS, path: 'a.ts', source: 'commit', sha: 'abc123', force: false });
  });

  it('PR 출처는 PR 번호로 내용을 받아 같은 diff로 그린다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'x\n', new: 'y\n' });
    const { host } = mount({ source: 'pr', cwd: WS, path: 'a.ts', number: 7, repo: 'octo/demo' } as DiffSource);
    await settle();
    // 탭을 연 저장소를 함께 보내 origin이 바뀐 폴더에서 다른 저장소의 같은 번호 PR을 읽지 않게 한다.
    expect(m.invoke).toHaveBeenCalledWith('github_pr_file_versions', { cwd: WS, repo: 'octo/demo', number: 7, path: 'a.ts', force: false });
    expect(m.invoke).not.toHaveBeenCalledWith('git_file_versions', expect.anything());
    expect(host.querySelectorAll('.dt-line.dt-add')).toHaveLength(1);
  });

  it('이진 파일과 큰 파일은 글 대신 안내만 보인다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: null, new: null, binary: true });
    const { host: binary } = mount(WORKTREE);
    await settle();
    expect(binary.querySelector('.dt-line')).toBeNull();
    expect(binary.querySelector('.dt-msg')).not.toBeNull();
    dispose?.();
    m.invoke.mockResolvedValueOnce({ root: WS, old: null, new: null, tooLarge: true });
    const { host: large } = mount(WORKTREE);
    await settle();
    expect(large.querySelector('.dt-line')).toBeNull();
    expect(large.querySelector('.dt-msg')).not.toBeNull();
    // '그래도 열기'는 크기와 상관없이 다시 받아 그린다(spec/02 6.3절 500MB 확인).
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\n', new: 'b\n' });
    large.querySelector<HTMLElement>('[data-probe="diff.openAnyway"]')!.click();
    await settle();
    expect(m.invoke).toHaveBeenLastCalledWith('git_file_versions', expect.objectContaining({ force: true }));
    expect(large.querySelectorAll('.dt-line.dt-add')).toHaveLength(1);
  });

  it('새 쪽 줄 번호를 누르고 메모를 보내면 블록과 메모가 실행 중인 세션에 간다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\nb\n', new: 'a\nB\n' });
    m.request.mockResolvedValueOnce(undefined);
    const { host } = mount(WORKTREE);
    await settle();
    const add = host.querySelector('.dt-line.dt-add')!;
    click(add.querySelectorAll('b')[1]);
    await settle();
    type(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!, '이름을 바꿔 줘');
    click(host.querySelector('[data-probe="diff.note.send"]')!);
    await settle();
    expect(m.request).toHaveBeenCalledTimes(1);
    const [method, params] = m.request.mock.calls[0];
    expect(method).toBe('session.sendPrompt');
    expect(params.sessionId).toBe('s1');
    expect(params.text).toBe(
      '<agentbridge-diff-note>\n파일: a.ts\n줄: 2-2 (새 파일 쪽)\n코드: B\n</agentbridge-diff-note>\n이름을 바꿔 줘',
    );
    expect(host.querySelector('[data-probe="diff.note"]')).toBeNull();
  });

  // 잡는 결함: 줄의 '+'로 연 메모 칸을 같은 단추로 닫지 못하거나, 열린 동안에도 '+'로 남아 무엇을 누르면 닫히는지 알 수 없다.
  it("줄의 '+'는 메모 칸이 열리면 '−'가 되고 누르면 닫힌다", async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\nb\n', new: 'a\nB\n' });
    const { host } = mount(WORKTREE);
    await settle();
    const btn = () => host.querySelector('.dt-line.dt-add [data-probe="diff.add"]')!;
    click(btn());
    await settle();
    expect(host.querySelector('[data-probe="diff.note"]')).not.toBeNull();
    expect(btn().classList.contains('dt-open')).toBe(true);
    click(btn());
    await settle();
    expect(host.querySelector('[data-probe="diff.note"]')).toBeNull();
    expect(btn().classList.contains('dt-open')).toBe(false);
  });

  // 잡는 결함: 본문을 내려 글이 머리 줄 아래로 깔려도 경계선이 없어 머리와 본문이 섞여 보이거나, 맨 위로 돌아와도 선이 남는다.
  it('본문이 스크롤되면 머리 줄 아래에 선을 긋고 맨 위로 오면 지운다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\nb\n', new: 'a\nB\n' });
    const { host } = mount(WORKTREE);
    await settle();
    const head = host.querySelector('[data-probe="diff.head"]')!;
    const sc = host.querySelector<HTMLElement>('.dt-scroll')!;
    sc.scrollTop = 40;
    sc.dispatchEvent(new Event('scroll'));
    expect(head.classList.contains('scrolled')).toBe(true);
    sc.scrollTop = 0;
    sc.dispatchEvent(new Event('scroll'));
    expect(head.classList.contains('scrolled')).toBe(false);
  });

  it('보내는 순간 세션이 끝났으면 보내지 않고 알린다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\nb\n', new: 'a\nB\n' });
    const { host } = mount(WORKTREE);
    await settle();
    click(host.querySelector('.dt-line.dt-add')!.querySelectorAll('b')[1]);
    await settle();
    type(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!, '메모');
    (m.state.sessions[WS][0] as { running: boolean }).running = false;
    click(host.querySelector('[data-probe="diff.note.send"]')!);
    await settle();
    expect(m.request).not.toHaveBeenCalled();
    expect(m.toast).toHaveBeenCalledWith(expect.objectContaining({ kind: 'error' }));
  });

  it('탭을 다시 고르면 다시 읽는다', async () => {
    m.invoke.mockResolvedValue({ root: WS, old: 'a\n', new: 'b\n' });
    const { setVisible } = mount(WORKTREE);
    await settle();
    expect(m.invoke).toHaveBeenCalledTimes(1);
    setVisible(false);
    await settle();
    setVisible(true);
    await settle();
    expect(m.invoke).toHaveBeenCalledTimes(2);
  });

  it('하위 폴더 워크스페이스에서는 메모 블록의 파일을 그 폴더 기준으로 쓴다', async () => {
    const SUB = '/repo/sub';
    m.state.sessions = { [SUB]: [session(true)] };
    m.invoke.mockResolvedValueOnce({ root: '/repo', old: 'a\nb\n', new: 'a\nB\n' });
    m.request.mockResolvedValueOnce(undefined);
    const { host } = mount({ source: 'worktree', cwd: SUB, path: 'sub/a.ts' }, SUB);
    await settle();
    click(host.querySelector('.dt-line.dt-add')!.querySelectorAll('b')[1]);
    await settle();
    type(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!, '메모');
    click(host.querySelector('[data-probe="diff.note.send"]')!);
    await settle();
    expect(m.request.mock.calls[0][1].text).toBe(
      '<agentbridge-diff-note>\n파일: a.ts\n줄: 2-2 (새 파일 쪽)\n코드: B\n</agentbridge-diff-note>\n메모',
    );
  });

  it('작업 트리 출처는 그 파일이 바뀔 때만 다시 읽는다', async () => {
    m.invoke.mockResolvedValue({ root: WS, old: 'a\n', new: 'b\n' });
    mount(WORKTREE);
    await settle();
    emit({ workspacePath: WS, changes: [{ path: `${WS}/other.ts`, kind: 'modify' }] });
    await settle();
    expect(m.invoke).toHaveBeenCalledTimes(1);
    emit({ workspacePath: WS, changes: [{ path: `${WS}/a.ts`, kind: 'modify' }] });
    await settle();
    expect(m.invoke).toHaveBeenCalledTimes(2);
  });

  it('스테이징 출처는 파일이 바뀌어도 다시 읽지 않는다', async () => {
    m.invoke.mockResolvedValue({ root: WS, old: 'a\n', new: 'b\n' });
    mount({ source: 'staged', cwd: WS, path: 'a.ts' });
    await settle();
    emit({ workspacePath: WS, changes: [{ path: `${WS}/a.ts`, kind: 'modify' }] });
    await settle();
    expect(m.invoke).toHaveBeenCalledTimes(1);
  });

  it('목록은 끝난 세션도 보이고, 보낼 때 끝났으면 거절한다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\nb\n', new: 'a\nB\n' });
    m.state.sessions = { [WS]: [session(true), { ...session(false), sessionId: 's2', title: 'old' }] };
    const { host } = mount(WORKTREE);
    await settle();
    click(host.querySelector('.dt-line.dt-add')!.querySelectorAll('b')[1]);
    await settle();
    click(host.querySelector('[data-probe="diff.note.session"]')!);
    await settle();
    expect(overlayMenu().map((i) => i.id)).toEqual(['s1', 's2']);
    expect(overlayMenu()[1].textContent).toContain('old');
  });

  // 잡는 결함: 메모 세션 고르기가 클릭만 받는 칸이라 Tab으로 못 가고 Enter로 못 열며, 닫은 뒤 초점이 그 칸으로 안 돌아온다.
  // 고른 세션이 보내는 자리에 그대로 반영돼야 한다.
  it('메모 세션 고르기: Tab으로 닿는 단추, Enter로 열고, 방향키로 고르면 그 세션으로 보내며, 닫으면 그 단추로 초점이 돌아온다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\nb\n', new: 'a\nB\n' });
    m.state.sessions = { [WS]: [session(true), { ...session(false), sessionId: 's2', title: 'old' }] };
    const { host } = mount(WORKTREE);
    await settle();
    click(host.querySelector('.dt-line.dt-add')!.querySelectorAll('b')[1]);
    await settle();
    const pick = host.querySelector<HTMLElement>('[data-probe="diff.note.session"]')!;
    expect(pick.tagName).toBe('BUTTON');
    pick.focus();
    pick.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    await settle();
    expect(overlayMenu().map((i) => i.id)).toEqual(['s1', 's2']);
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await settle();
    expect(overlayLayer.querySelector('.mn')).toBeNull();
    expect(document.activeElement).toBe(pick);
    type(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!, '메모');
    click(host.querySelector<HTMLButtonElement>('[data-probe="diff.note.send"]')!);
    await settle();
    expect(m.request).not.toHaveBeenCalled();
    expect(m.toast).toHaveBeenCalledWith(expect.objectContaining({ kind: 'error' }));
  });

  it('끝난 세션으로 보내면 보내지 않고 알린다(전송 단추는 누를 수 있다)', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\nb\n', new: 'a\nB\n' });
    m.state.sessions = { [WS]: [{ ...session(false), sessionId: 's2' }] };
    const { host } = mount(WORKTREE);
    await settle();
    click(host.querySelector('.dt-line.dt-add')!.querySelectorAll('b')[1]);
    await settle();
    type(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!, '메모');
    const send = host.querySelector<HTMLButtonElement>('[data-probe="diff.note.send"]')!;
    expect(send.disabled).toBe(false);
    click(send);
    await settle();
    expect(m.request).not.toHaveBeenCalled();
    expect(m.toast).toHaveBeenCalledWith(expect.objectContaining({ kind: 'error' }));
  });

  it('다시 읽은 뒤에도 고른 줄을 따라가 메모 칸을 그 줄 아래에 둔다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\nb\n', new: 'a\nB\n' });
    const { host } = mount(WORKTREE);
    await settle();
    click(host.querySelector('.dt-line.dt-add')!.querySelectorAll('b')[1]);
    await settle();
    type(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!, '메모');
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\nb\n', new: 'X\na\nB\n' });
    emit({ workspacePath: WS, changes: [{ path: `${WS}/a.ts`, kind: 'modify' }] });
    await settle();
    const row = [...host.querySelectorAll('.dt-line')].find((r) => r.querySelector('.dt-code')?.textContent === 'B')!;
    expect(row.nextElementSibling?.getAttribute('data-probe')).toBe('diff.note');
    expect(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!.value).toBe('메모');
  });

  it('고른 줄이 사라지면 선택은 풀고 메모 글은 남기고 알린다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\nb\n', new: 'a\nB\n' });
    const { host } = mount(WORKTREE);
    await settle();
    click(host.querySelector('.dt-line.dt-add')!.querySelectorAll('b')[1]);
    await settle();
    type(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!, '메모');
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'a\nb\n', new: 'a\nc\n' });
    emit({ workspacePath: WS, changes: [{ path: `${WS}/a.ts`, kind: 'modify' }] });
    await settle();
    expect(host.querySelector('[data-probe="diff.note"]')).toBeNull();
    expect(host.querySelector('[data-probe="diff.lost"]')?.textContent).toContain('메모');
    expect(m.toast).toHaveBeenCalledWith(expect.objectContaining({ kind: 'warn' }));
    // 다른 줄을 고르면 남겨 둔 글이 새 메모 칸에 들어간다.
    click(host.querySelector('.dt-line.dt-add')!.querySelectorAll('b')[1]);
    await settle();
    expect(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!.value).toBe('메모');
  });

  it('Git 변경 알림이 오면 작업 트리와 스테이징 출처를 다시 읽고 커밋 출처는 읽지 않는다', async () => {
    m.invoke.mockResolvedValue({ root: WS, old: 'a\n', new: 'b\n' });
    mount({ source: 'staged', cwd: WS, path: 'a.ts' });
    await settle();
    m.gitListeners.forEach((fn) => fn('/other'));
    await settle();
    expect(m.invoke).toHaveBeenCalledTimes(1);
    m.gitListeners.forEach((fn) => fn(WS));
    await settle();
    expect(m.invoke).toHaveBeenCalledTimes(2);
    dispose?.();
    m.invoke.mockClear();
    mount({ source: 'commit', cwd: WS, path: 'a.ts', sha: 'abc' });
    await settle();
    m.invoke.mockClear();
    m.gitListeners.forEach((fn) => fn(WS));
    await settle();
    expect(m.invoke).not.toHaveBeenCalled();
  });

  // 같은 종류·글의 줄이 여럿일 때 이웃 줄(문맥 2줄)이 달라졌으면 가까운 줄로 옮기지 않고 선택을 푼다.
  const addRowWith = (host: HTMLElement, text: string, nth: number) =>
    [...host.querySelectorAll('.dt-line.dt-add')].filter((r) => r.querySelector('.dt-code')?.textContent === text)[nth]!;

  it('이웃 줄이 달라진 같은 글 줄에는 메모를 옮기지 않고 선택을 풀며 글을 남긴다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'z\n', new: 'a\n}\nb\n}\nc\n' });
    const { host } = mount(WORKTREE);
    await settle();
    click(addRowWith(host, '}', 1).querySelectorAll('b')[1]);
    await settle();
    type(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!, '메모');
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'z\n', new: 'a\n}\nq\n}\nc\n' });
    emit({ workspacePath: WS, changes: [{ path: `${WS}/a.ts`, kind: 'modify' }] });
    await settle();
    expect(host.querySelector('[data-probe="diff.note"]')).toBeNull();
    expect(host.querySelector('[data-probe="diff.lost"]')?.textContent).toContain('메모');
  });

  it('이웃 줄까지 같은 줄이 둘이면 어느 쪽인지 정하지 않고 선택을 푼다', async () => {
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'z\n', new: 'a\n}\nb\n}\nc\n' });
    const { host } = mount(WORKTREE);
    await settle();
    click(addRowWith(host, '}', 1).querySelectorAll('b')[1]);
    await settle();
    type(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!, '메모');
    m.invoke.mockResolvedValueOnce({ root: WS, old: 'z\n', new: 'a\n}\nb\n}\nc\n}\nb\n}\nc\n' });
    emit({ workspacePath: WS, changes: [{ path: `${WS}/a.ts`, kind: 'modify' }] });
    await settle();
    expect(host.querySelector('[data-probe="diff.note"]')).toBeNull();
    expect(host.querySelector('[data-probe="diff.lost"]')?.textContent).toContain('메모');
  });

  it('범위 끝점은 묶음 안이 아니라 파일 전체에서 하나여야 한다. 다른 묶음에 같은 줄이 있으면 선택을 푼다', async () => {
    const middle = ['c1', 'c2', 'c3', 'c4', 'c5', 'c6', 'c7'];
    const next = ['S', 'p', 'q', 'T', 'u', ...middle, 'r', 'p', 'q', 'T', 'u', 'c1'].join('\n') + '\n';
    const old = middle.join('\n') + '\n';
    m.invoke.mockResolvedValueOnce({ root: WS, old, new: next });
    const { host } = mount(WORKTREE);
    await settle();
    click(addRowWith(host, 'S', 0).querySelectorAll('b')[1]);
    await settle();
    click(addRowWith(host, 'T', 0).querySelectorAll('b')[1], { shiftKey: true });
    await settle();
    type(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!, '메모');
    m.invoke.mockResolvedValueOnce({ root: WS, old, new: next });
    emit({ workspacePath: WS, changes: [{ path: `${WS}/a.ts`, kind: 'modify' }] });
    await settle();
    expect(host.querySelector('[data-probe="diff.note"]')).toBeNull();
    expect(host.querySelector('[data-probe="diff.lost"]')?.textContent).toContain('메모');
  });

  it('같은 줄이 아주 많은 큰 파일에서도 다시 읽기가 제곱 시간이 되지 않는다', async () => {
    const N = 40000;
    const old = '}\n'.repeat(N);
    const next = 'Y\n' + '}\n'.repeat(N);
    m.invoke.mockResolvedValueOnce({ root: WS, old, new: next });
    const { host } = mount(WORKTREE);
    await settle();
    click(host.querySelector('.dt-line.dt-ctx')!.querySelectorAll('b')[1]);
    await settle();
    m.invoke.mockResolvedValueOnce({ root: WS, old, new: next });
    const t0 = performance.now();
    emit({ workspacePath: WS, changes: [{ path: `${WS}/a.ts`, kind: 'modify' }] });
    await settle();
    expect(performance.now() - t0).toBeLessThan(1000);
    expect(host.querySelector('[data-probe="diff.note"]')).not.toBeNull();
  });
});
