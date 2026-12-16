// 세션 탭이 붙는 때(계획 4.2절): 되살린 탭은 처음 보일 때 붙고, session.openTab으로 생긴 탭은 보이지 않아도 바로 붙는다.
// core 연결·앱 저장소·xterm·Tauri 창은 가짜다.
import { createSignal } from 'solid-js';
import { render } from 'solid-js/web';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { AttachTarget, SessionAttach } from '../../core/link';

const targets: AttachTarget[] = [];
let failCreate = false;

vi.mock('../../core/client', () => ({
  attachSession: async (t: AttachTarget): Promise<SessionAttach> => {
    targets.push(t);
    if (failCreate && 'create' in t) throw new Error('spawn failed');
    const sessionId = 'open' in t ? t.open.sessionId : 'new';
    return {
      sessionId,
      snapshot: { seq: 0, dataBase64: '' },
      cols: 80,
      rows: 24,
      running: true,
      openGen: 1,
      onOutput: () => () => undefined,
      onReset: () => () => undefined,
      onGone: () => () => undefined,
      ack: () => undefined,
      resize: async () => undefined,
      detach: async () => undefined,
      release: () => undefined,
    };
  },
  request: async () => ({}),
  conn: () => ({ epoch: 1, state: 'ready' }),
  on: () => () => undefined,
  onReady: () => () => undefined,
  onWorkspaces: () => () => undefined,
  setWorkspaces: async () => ({ workspaces: [] }),
}));
vi.mock('../../overlays', () => ({ toast: async () => null, confirm: async () => null }));
vi.mock('../../app_store/api', () => ({
  readAppSettings: async () => ({ terminal: { shell: null, fontSize: 13 } }),
  readWindowState: async () => null,
  writeWindowState: async () => undefined,
}));
vi.mock('./term', () => ({
  createTerm: () => ({
    measure: () => ({ cols: 100, rows: 30 }),
    setWebgl: () => undefined,
    focus: () => undefined,
    dispose: () => undefined,
    snapshot: () => undefined,
    output: () => undefined,
    text: () => undefined,
    ptySize: () => undefined,
  }),
}));
vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: () => ({ onDragDropEvent: async () => () => undefined }),
}));

globalThis.ResizeObserver ??= class {
  observe(): void {}
  disconnect(): void {}
} as unknown as typeof ResizeObserver;

const { SessionBody } = await import('./Body');
const { attachNow } = await import('./live');
const store = await import('../../state/store');

const settle = async () => {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};

function mount(sessionId: string) {
  const tab = { id: `t-${sessionId}`, kind: 'session', title: 'x', data: { sessionId } };
  store.openTab('/ws/a', tab, { focus: false });
  const el = document.createElement('div');
  document.body.append(el);
  const [visible, setVisible] = createSignal(false);
  const dispose = render(() => <SessionBody tab={tab} visible={visible()} focused={false} kind="session" />, el);
  return { dispose, setVisible };
}

describe('세션 탭이 붙는 때', () => {
  afterEach(() => {
    targets.length = 0;
  });

  // 잡는 결함: 되살린 탭 20개가 앱을 열자마자 모두 붙어(spec/02 6.1절), 보지도 않는 세션을 이어 열고 PTY를 띄운다.
  it('되살린 탭은 보이기 전에는 붙지 않고 처음 보일 때 잰 크기로 붙는다', async () => {
    store.openWorkspace('/ws/a');
    const { dispose, setVisible } = mount('s1');
    await settle();
    expect(targets).toEqual([]);
    setVisible(true);
    await settle();
    expect(targets).toEqual([{ open: { sessionId: 's1', cols: 100, rows: 30 } }]);
    dispose();
  });

  // 잡는 결함: session.openTab으로 생긴 탭이 보일 때까지 붙지 않다가 닫히면, core가 이 화면을 '붙을 화면'으로 계속 쳐서
  // 세션이 끝나지 않는다(spec/03 7.3절).
  it('session.openTab으로 생긴 탭은 보이지 않아도 바로 붙는다', async () => {
    store.openWorkspace('/ws/a');
    attachNow.add('s2');
    const { dispose } = mount('s2');
    await settle();
    expect(targets).toEqual([{ open: { sessionId: 's2', cols: 80, rows: 24 } }]);
    dispose();
  });
  // 잡는 결함: 세션 만들기가 실패하면 첫 지시(첨부 경로 포함)와 고른 하니스·모델이 탭과 함께 사라져 다시 써야 한다.
  it('만들기가 실패하면 탭을 닫고 pending 내용을 새 세션 화면 초안으로 돌려준다', async () => {
    store.openWorkspace('/ws/a');
    failCreate = true;
    const pending = { harness: 'codex' as const, model: 'gpt-5', effort: 'high', prompt: '고쳐 줘 @a.png' };
    const tab = { id: 't-new', kind: 'session', title: 'Codex', data: { pending } };
    store.openTab('/ws/a', tab, { focus: true });
    const el = document.createElement('div');
    document.body.append(el);
    const dispose = render(() => <SessionBody tab={tab} visible={true} focused={false} kind="session" />, el);
    await settle();
    failCreate = false;
    expect(JSON.stringify(store.state.workspaces)).not.toContain('t-new');
    expect(store.state.center).toBe('new-session');
    expect(store.state.newSessionDraft).toEqual({ workspacePath: '/ws/a', ...pending });
    dispose();
  });
});
