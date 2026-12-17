// 컨텍스트 몸체를 실제 Solid 렌더로 마운트한다. core 연결·앱 저장소·오버레이만 가짜다.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import type { ContextGetResult } from '@agentbridge/ui/protocol';

const ctx: ContextGetResult = {
  irSource: 'none',
  hooks: [],
  snapshots: [],
  turns: [
    {
      id: 't1',
      workspaceId: 'w1',
      sessionId: 's1',
      model: 'claude',
      startedAt: '2026-12-02T01:00:00Z',
      completedAt: '2026-12-02T01:01:00Z',
      user: '첫 줄\n둘째 줄',
      userBytes: 14,
      assistantBody: '답',
      assistantBodyBytes: 3,
      toolCalls: [],
    },
  ],
};
const request = vi.fn(async (method: string, _params?: unknown): Promise<unknown> => (method === 'context.get' ? ctx : null));
vi.mock('../../core/client', () => ({
  request: (method: string, params?: unknown) => request(method, params),
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
  conn: () => ({ epoch: 1, state: 'ready' }),
  CoreError: class CoreError extends Error {},
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: 'w1' })) }),
}));
vi.mock('../../app_store/api', () => ({
  readAppSettings: async () => ({ confirmClose: false }),
  readWindowState: async () => null,
  writeWindowState: async () => {},
}));
vi.mock('../../overlays', () => ({
  openMenu: vi.fn(async () => null),
  openPopover: () => () => {},
  confirm: vi.fn(async () => null),
  toast: vi.fn(async () => null),
}));

import { ContextScreen } from './ContextScreen';
import { closeWorkspace, openContext, state } from '../../state/store';

let host: HTMLDivElement;
let dispose: (() => void) | undefined;

beforeEach(() => {
  request.mockClear();
  host = document.createElement('div');
  document.body.append(host);
});
afterEach(() => {
  dispose?.();
  dispose = undefined;
  for (const w of [...state.workspaces]) closeWorkspace(w.path); // store는 모듈 하나라 시험 사이에 남는다
  host.remove();
  vi.restoreAllMocks();
});

describe('대화 줄 펼침', () => {
  // 잡는 결함: 펼친 대화 줄에 사용자 입력이 없어 긴 지시를 다시 읽을 수 없다. 펼치면 입력 전문(여러 줄)이 보이고,
  // 접힌 줄은 첫 줄만 보인다.
  it('shows the whole user input once a turn row is open, and keeps only its first line on the collapsed row', async () => {
    openContext('/repo', { kind: 'turns', turnId: 't1' });
    dispose = render(() => <ContextScreen />, host);
    const detail = await vi.waitFor(() => {
      const el = host.querySelector<HTMLElement>('[data-probe="context.list.detail"]');
      if (!el) throw new Error('detail not rendered yet');
      return el;
    });
    expect(detail.textContent).toContain('둘째 줄');
    expect(host.querySelector('[data-probe="context.list.row"] .ctx-title')?.textContent).toBe('첫 줄');
  });
});

describe('검색에서 연 스냅샷', () => {
  // 잡는 결함: 요약이 없어 최신 스냅샷의 요약을 대신 보일 때 그 스냅샷은 목록에서 빠져, 검색 결과에서 고르면 있는 스냅샷이 '없음'으로 뜬다.
  it('opens the newest snapshot a search result points at even though the summary already shows it', async () => {
    const ir = { meta: { updatedAt: '2026-12-02T01:00:00Z', lastModel: 'claude' }, intent: { goal: '스냅샷 목표' }, decisions: [], pending: [], files: [], commands: [], tests: [], blockers: [] } as never;
    const entry = (name: string) => ({ name, archivedAt: '2026-12-02T01:00:00Z', ir, turnCount: 3 }) as never;
    const withSnapshots = { ...ctx, irSource: 'snapshot', ir, snapshots: [entry('newest'), entry('older')] } as ContextGetResult;
    request.mockImplementation(async (method: string) => (method === 'context.get' ? withSnapshots : null));
    openContext('/repo', { kind: 'snapshot', name: 'newest' });
    dispose = render(() => <ContextScreen />, host);
    await vi.waitFor(() => {
      if (!host.querySelector('[data-probe="context.list.detail"]')) throw new Error('not rendered yet ');
    });
    expect(host.textContent).not.toContain('No snapshot');
    expect(host.querySelectorAll('[data-probe="context.list.row"]')).toHaveLength(2);
    expect(host.querySelector('.ctx-snap')).not.toBeNull(); // 그 스냅샷 행이 펼쳐졌다
  });
});

