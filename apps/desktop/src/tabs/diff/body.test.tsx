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
vi.mock('../../overlays', () => ({ toast: m.toast, openPopover: () => () => undefined }));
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

const { DiffBody } = await import('./Body');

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

function mount(data: DiffSource, visible = () => true) {
  const host = document.createElement('div');
  document.body.append(host);
  m.state.workspaces = [
    {
      path: WS,
      workspaceId: 'w1',
      title: 'ws',
      focusGroupId: 'g',
      layout: { group: 'g' },
      groups: { g: { id: 'g', tabs: [{ id: TAB, kind: 'diff', title: 'a.ts', data }], activeTabId: TAB } },
    },
  ];
  dispose = render(() => <DiffBody tab={{ id: TAB, kind: 'diff', title: 'a.ts', data }} visible={visible()} focused />, host);
  return host;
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
  m.invoke.mockReset();
  m.request.mockReset();
  m.toast.mockReset();
  m.listeners.clear();
  m.state.sessions = { [WS]: [session(true)] };
});

afterEach(() => {
  dispose?.();
  dispose = null;
  document.body.innerHTML = '';
});

describe('diff 탭 몸체', () => {
  it('작업 트리 출처는 저장소 기준 경로로 읽고 바뀐 줄을 그린다', async () => {
    m.invoke.mockResolvedValueOnce({ old: 'a\nb\n', new: 'a\nB\n' });
    const host = mount(WORKTREE);
    await settle();
    expect(m.invoke).toHaveBeenCalledWith('git_file_versions', { cwd: WS, path: 'a.ts', source: 'worktree' });
    expect(host.querySelectorAll('.ln.del')).toHaveLength(1);
    expect(host.querySelectorAll('.ln.add')).toHaveLength(1);
    expect(host.querySelector('.hk')?.textContent).toBe('@@ -1,2 +1,2 @@');
  });

  it('커밋 출처는 sha를 함께 보낸다', async () => {
    m.invoke.mockResolvedValueOnce({ old: 'x\n', new: 'y\n' });
    mount({ source: 'commit', cwd: WS, path: 'a.ts', sha: 'abc123' });
    await settle();
    expect(m.invoke).toHaveBeenCalledWith('git_file_versions', { cwd: WS, path: 'a.ts', source: 'commit', sha: 'abc123' });
  });

  it('PR 출처는 읽지 않고 안내만 한다', async () => {
    const host = mount({ source: 'pr', cwd: WS, path: 'a.ts', number: 7 });
    await settle();
    expect(m.invoke).not.toHaveBeenCalled();
    expect(host.querySelector('[data-probe="diff.pending"]')).not.toBeNull();
  });

  it('이진 파일과 큰 파일은 글 대신 안내만 보인다', async () => {
    m.invoke.mockResolvedValueOnce({ old: null, new: null, binary: true });
    const binary = mount(WORKTREE);
    await settle();
    expect(binary.querySelector('.ln')).toBeNull();
    expect(binary.querySelector('.msg')).not.toBeNull();
    dispose?.();
    m.invoke.mockResolvedValueOnce({ old: null, new: null, tooLarge: true });
    const large = mount(WORKTREE);
    await settle();
    expect(large.querySelector('.ln')).toBeNull();
    expect(large.querySelector('.msg')).not.toBeNull();
  });

  it('새 쪽 줄 번호를 누르고 메모를 보내면 블록과 메모가 실행 중인 세션에 간다', async () => {
    m.invoke.mockResolvedValueOnce({ old: 'a\nb\n', new: 'a\nB\n' });
    m.request.mockResolvedValueOnce(undefined);
    const host = mount(WORKTREE);
    await settle();
    const add = host.querySelector('.ln.add')!;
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

  it('보내는 순간 세션이 끝났으면 보내지 않고 알린다', async () => {
    m.invoke.mockResolvedValueOnce({ old: 'a\nb\n', new: 'a\nB\n' });
    const host = mount(WORKTREE);
    await settle();
    click(host.querySelector('.ln.add')!.querySelectorAll('b')[1]);
    await settle();
    type(host.querySelector<HTMLTextAreaElement>('[data-probe="diff.note.textarea"]')!, '메모');
    (m.state.sessions[WS][0] as { running: boolean }).running = false;
    click(host.querySelector('[data-probe="diff.note.send"]')!);
    await settle();
    expect(m.request).not.toHaveBeenCalled();
    expect(m.toast).toHaveBeenCalledWith(expect.objectContaining({ kind: 'error' }));
  });

  it('탭을 다시 고르면 다시 읽는다', async () => {
    m.invoke.mockResolvedValue({ old: 'a\n', new: 'b\n' });
    const [visible, setVisible] = createSignal(true);
    mount(WORKTREE, () => visible());
    await settle();
    expect(m.invoke).toHaveBeenCalledTimes(1);
    setVisible(false);
    await settle();
    setVisible(true);
    await settle();
    expect(m.invoke).toHaveBeenCalledTimes(2);
  });

  it('작업 트리 출처는 그 파일이 바뀔 때만 다시 읽는다', async () => {
    m.invoke.mockResolvedValue({ old: 'a\n', new: 'b\n' });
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
    m.invoke.mockResolvedValue({ old: 'a\n', new: 'b\n' });
    mount({ source: 'staged', cwd: WS, path: 'a.ts' });
    await settle();
    emit({ workspacePath: WS, changes: [{ path: `${WS}/a.ts`, kind: 'modify' }] });
    await settle();
    expect(m.invoke).toHaveBeenCalledTimes(1);
  });
});
