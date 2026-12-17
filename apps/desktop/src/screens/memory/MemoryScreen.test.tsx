// 메모리 화면을 실제 DOM에 마운트한다. core 연결·알림·확인 창·파일 열기·앱 상태만 가짜다.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import type { MemoryEntry } from '@agentbridge/ui/protocol';
import { request } from '../../core/client';
import { confirm, toast } from '../../overlays';
import { MemoryScreen } from './MemoryScreen';

const store = vi.hoisted(() => ({
  focusPath: '/repo' as string | null,
  workspaces: [] as { path: string; workspaceId: string | null; title: string }[],
}));
const core = vi.hoisted(() => ({
  request: vi.fn(),
  on: vi.fn(() => () => {}),
  onReady: vi.fn(() => () => {}),
}));

vi.mock('../../core/client', () => ({
  request: core.request,
  on: core.on,
  onReady: core.onReady,
}));
vi.mock('../../state/store', () => ({
  state: store,
  errorText: (e: unknown) => String(e),
  closeScreen: vi.fn(),
}));
vi.mock('../../overlays', () => ({
  confirm: vi.fn(async () => null),
  toast: vi.fn(async () => null),
  openMenu: vi.fn(async () => null),
}));
vi.mock('../../panels/files/api', () => ({ fsReveal: vi.fn(async () => undefined) }));

const entry = (name: string, type: MemoryEntry['type'], over: Partial<MemoryEntry> = {}): MemoryEntry => ({
  name,
  description: `${name} 설명`,
  type,
  pinned: false,
  path: `/docs/${name}.md`,
  ...over,
});
const GLOBAL = [entry('global-note', 'feedback')];
const PROJECT = [entry('proj-note', 'project')];

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const requestCalls = (method: string) => vi.mocked(request).mock.calls.filter(([m]) => m === method);

let host: HTMLDivElement;
let dispose: (() => void) | undefined;

function mount(): void {
  host = document.createElement('div');
  document.body.append(host);
  dispose = render(() => <MemoryScreen />, host);
}

const rowTitled = (title: string): HTMLElement =>
  [...host.querySelectorAll<HTMLElement>('[data-probe="memory.list.row"]')].find(
    (r) => r.querySelector('.t')?.textContent === title,
  )!;
const tabWith = (label: string): HTMLButtonElement =>
  [...host.querySelectorAll<HTMLButtonElement>('[data-probe="memory.scope"] button')].find((b) =>
    b.textContent?.startsWith(label),
  )!;
const waitRows = () => vi.waitFor(() => expect(host.querySelectorAll('[data-probe="memory.list.row"]').length).toBeGreaterThan(0));

beforeEach(() => {
  store.focusPath = '/repo';
  store.workspaces = [{ path: '/repo', workspaceId: 'w1', title: 'repo' }];
  vi.mocked(request).mockReset();
  // 응답 모양은 메서드마다 다르므로 명령 이름별 타입 검사를 우회한다(가짜는 응답 모양만 흉내 낸다).
  vi.mocked(request).mockImplementation((async (method: string, params?: unknown) => {
    const p = params as { scope?: 'global' | 'project'; name?: string };
    switch (method) {
      case 'memory.list':
        return { global: GLOBAL, project: PROJECT, projectKey: 'k' };
      case 'memory.paths':
        return { global: '/g/docs', project: '/p/docs' };
      case 'memory.read':
        return { ...entry(p.name!, 'project'), scope: p.scope, body: '본문' };
      default:
        return undefined;
    }
  }) as unknown as typeof request);
  vi.mocked(confirm).mockReset();
  vi.mocked(toast).mockClear();
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  host?.remove();
});

describe('MemoryScreen 삭제 확인', () => {
  it.each(['cancel', null])('확인 창 답이 %s이면 기억을 지우지 않는다', async (answer) => {
    vi.mocked(confirm).mockResolvedValueOnce(answer);
    mount();
    await waitRows();

    rowTitled('global note').querySelector<HTMLElement>('.ab.del')!.click();
    await settle();

    expect(confirm).toHaveBeenCalledOnce();
    expect(requestCalls('memory.delete')).toEqual([]);
  });

  it('프로젝트 기억을 지우면 자리와 워크스페이스를 함께 보낸다', async () => {
    vi.mocked(confirm).mockResolvedValueOnce('delete');
    mount();
    await waitRows();

    tabWith('repo').click();
    await settle();
    rowTitled('proj note').querySelector<HTMLElement>('.ab.del')!.click();
    await settle();

    expect(requestCalls('memory.delete')).toEqual([
      ['memory.delete', { scope: 'project', name: 'proj-note', workspaceId: 'w1' }],
    ]);
  });
});

describe('MemoryScreen 프로젝트 자리 요청', () => {
  it('프로젝트 기억을 열고 고정할 때 워크스페이스를 함께 보낸다', async () => {
    mount();
    await waitRows();

    tabWith('repo').click();
    await settle();
    rowTitled('proj note').click();
    await settle();
    host.querySelector<HTMLElement>('[data-probe="memory.doc.pin"]')!.click();
    await settle();

    expect(requestCalls('memory.read')).toContainEqual([
      'memory.read',
      { scope: 'project', name: 'proj-note', workspaceId: 'w1' },
    ]);
    expect(requestCalls('memory.setPinned')).toEqual([
      ['memory.setPinned', { scope: 'project', name: 'proj-note', pinned: true, workspaceId: 'w1' }],
    ]);
  });

  it('초점 워크스페이스가 없으면 기억 목록을 요청하지 않는다', async () => {
    store.focusPath = null;
    store.workspaces = [];
    mount();
    await settle();

    expect(requestCalls('memory.list')).toEqual([]);
    expect(toast).not.toHaveBeenCalled();
  });
});
