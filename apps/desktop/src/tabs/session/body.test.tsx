// 세션 탭이 붙는 때(계획 4.2절): 되살린 탭은 처음 보일 때 붙고, session.openTab으로 생긴 탭은 보이지 않아도 바로 붙는다.
// core 연결·앱 저장소·xterm·Tauri 창은 가짜다.
import { createSignal } from 'solid-js';
import { render } from 'solid-js/web';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { AttachTarget, SessionAttach } from '../../core/link';

const targets: AttachTarget[] = [];
const app = vi.hoisted(() => ({
  listeners: [] as ((s: { terminal: { fontSize: number; gpu?: boolean }; font: string }) => void)[],
  fonts: [] as number[],
  webgl: [] as boolean[],
}));
const calls: string[] = [];
/** 참이 아니면 앱 설정 읽기를 이 약속이 풀릴 때까지 붙잡는다(초기화 중 상태를 만든다). */
const gate = { p: null as Promise<void> | null };
let failCreate = false;
/** session.list가 답하는 세션 목록. */
let sessionList: unknown[] = [];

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
  request: async (method: string, params: { dataBase64?: string; path?: string; sessionId?: string }) => {
    if (method === 'session.input') calls.push(`input ${atob(params.dataBase64 ?? '')}`);
    if (method === 'attachment.import') {
      calls.push(`import ${params.path} ${params.sessionId}`);
      if (params.path?.includes('bad')) throw new Error('읽을 수 없음');
      return { path: `/att/${params.path!.split('/').pop()}` };
    }
    if (method === 'session.list') return sessionList;
    if (method === 'session.focus') calls.push(`focus ${(params as { cols?: number }).cols}`);
    return method === 'attachment.save' ? { path: '/att/a.png' } : {};
  },
  connOf: () => ({ epoch: 1, state: 'ready' }),
  conn: () => ({ epoch: 1, state: 'ready' }),
  on: () => () => undefined,
  onReady: () => () => undefined,
  onWorkspaces: () => () => undefined,
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `w${path}` })) }),
}));
vi.mock('../../overlays', () => ({ toast: async () => null, confirm: async () => null }));
vi.mock('../../app_store/api', () => ({
  readAppSettings: async () => {
    if (gate.p) await gate.p;
    return { terminal: { shell: null, fontSize: 13 }, font: 'Menlo' };
  },
  onAppSettings: (fn: (s: { terminal: { fontSize: number; gpu?: boolean } }) => void) => {
    app.listeners.push(fn);
    return () => {
      app.listeners = app.listeners.filter((x) => x !== fn);
    };
  },
  readWindowState: async () => null,
  writeWindowState: async () => undefined,
}));
vi.mock('./term', () => ({
  createTerm: () => ({
    measure: () => ({ cols: 100, rows: 30 }),
    setFontSize: (n: number) => app.fonts.push(n),
    setLineHeight: () => undefined,
    setFontFamily: () => undefined,
    setWebgl: (on: boolean) => app.webgl.push(on),
    parkWebgl: () => undefined,
    focus: () => undefined,
    dispose: () => undefined,
    snapshot: (_b: unknown, _c: number, _r: number, done?: () => void) => done?.(),
    output: () => undefined,
    text: () => undefined,
    ptySize: () => undefined,
  }),
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => undefined }));
vi.mock('../../invoke', () => ({
  call: async (cmd: string, args: { batch: number; path?: string }) => {
    calls.push(`${cmd} ${args.batch}${args.path ? ' ' + args.path : ''}`);
    return cmd === 'drop_read' ? { kind: 'file', dataBase64: 'eA==' } : undefined;
  },
}));

globalThis.ResizeObserver ??= class {
  observe(): void {}
  disconnect(): void {}
} as unknown as typeof ResizeObserver;

const { SessionBody } = await import('./Body');
const { attachNow, live } = await import('./live');
const store = await import('../../state/store');

const settle = async () => {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};

function mountFocusable(sessionId: string, initially: { visible: boolean; focused: boolean }) {
  const tab = { id: `t-${sessionId}`, kind: 'session', title: 'x', data: { sessionId } };
  store.openTab('/ws/a', tab, { focus: false });
  const el = document.createElement('div');
  document.body.append(el);
  const [visible, setVisible] = createSignal(initially.visible);
  const [focused, setFocused] = createSignal(initially.focused);
  const dispose = render(() => <SessionBody tab={tab} visible={visible()} focused={focused()} kind="session" />, el);
  return { dispose, show: () => (setVisible(true), setFocused(true)), hide: () => (setVisible(false), setFocused(false)) };
}

function mount(sessionId: string, path = '/ws/a') {
  const tab = { id: `t-${sessionId}`, kind: 'session', title: 'x', data: { sessionId } };
  store.openTab(path, tab, { focus: false });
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

  // 잡는 결함: 창을 다시 불러온 뒤 가려진 탭이 도는 세션에 붙지 않아, 앞 문서의 연결이 떠날 때 core가 그 세션(하니스 · 셸)을 끝낸다.
  // 끝난 세션의 가려진 탭은 그대로 붙지 않는다(위 시험). 목록은 탭보다 늦게 온다.
  it('되살린 탭의 세션이 이미 돌고 있으면 보이지 않아도 붙는다', async () => {
    store.openWorkspace('/ws/a');
    const running = mount('r1');
    const ended = mount('r2');
    await settle();
    const item = { model: 'claude', activity: 'idle', title: 'x', cwd: '/ws/a' };
    sessionList = [{ ...item, sessionId: 'r1', running: true }, { ...item, sessionId: 'r2', running: false }];
    await store.refreshSessions('/ws/a');
    await settle();
    expect(targets.map((t) => 'open' in t && t.open.sessionId)).toEqual(['r1']);
    sessionList = [];
    running.dispose();
    ended.dispose();
  });

  // 잡는 결함: 사용자가 탭을 골라 결과를 읽어도 session.focus가 안 나가 보드 카드가 미확인으로 남고, 다른 화면이 쥔 PTY 크기도
  // 안 바뀐다. 처음부터 초점을 가진 채 뜬 탭(복원)은 사용자가 고른 것이 아니라 보내지 않는다.
  it('이미 떠 있던 탭이 사용자가 골라 초점을 받으면 잰 크기로 session.focus를 보내고, 처음부터 초점이면 보내지 않는다', async () => {
    store.openWorkspace('/ws/a');
    calls.length = 0;
    const restored = mountFocusable('f1', { visible: true, focused: true });
    await settle();
    expect(calls.filter((c) => c.startsWith('focus'))).toEqual([]);
    restored.dispose();

    const picked = mountFocusable('f2', { visible: false, focused: false });
    await settle();
    picked.show();
    await settle();
    expect(calls.filter((c) => c.startsWith('focus'))).toEqual(['focus 100']);
    picked.dispose();
  });

  // 잡는 결함: 설정 읽기·xterm 로딩이 끝나기 전에 사용자가 탭을 고르면 컨트롤러가 없어 그 선택이 사라져 session.focus가 안 나간다.
  // 초기화가 끝날 때까지 선택을 보류했다가 한 번 보내고, 그 사이 탭을 떠났으면 보내지 않는다.
  it('초기화가 끝나기 전에 고른 탭의 선택은 초기화 뒤 한 번 보내고, 그 전에 떠났으면 버린다', async () => {
    store.openWorkspace('/ws/a');
    calls.length = 0;
    let open!: () => void;
    gate.p = new Promise<void>((r) => (open = r));
    const kept = mountFocusable('f3', { visible: false, focused: false });
    await settle();
    kept.show();
    await settle();
    expect(calls.filter((c) => c.startsWith('focus'))).toEqual([]);
    open();
    gate.p = null;
    await settle();
    expect(calls.filter((c) => c.startsWith('focus'))).toEqual(['focus 100']);
    kept.dispose();

    calls.length = 0;
    let open2!: () => void;
    gate.p = new Promise<void>((r) => (open2 = r));
    const left = mountFocusable('f4', { visible: false, focused: false });
    await settle();
    left.show();
    await settle();
    left.hide();
    await settle();
    open2();
    gate.p = null;
    await settle();
    expect(calls.filter((c) => c.startsWith('focus'))).toEqual([]);
    left.dispose();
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
  // 잡는 결함: 붙인 파일의 원래 경로가 첫 지시에 빠지거나, 세션 만들기가 실패하면 첫 지시 · 붙인 파일 · 고른 하니스 · 모델이
  // 탭과 함께 사라져 다시 써야 한다(spec/02 6.2절).
  it('만들기가 실패하면 탭을 닫고 pending 내용을 새 세션 화면 초안으로 돌려준다', async () => {
    store.openWorkspace('/ws/a');
    failCreate = true;
    const pending = { harness: 'codex' as const, model: 'gpt-5', effort: 'high', prompt: '고쳐 줘', files: ['/x/a b.png'] };
    const tab = { id: 't-new', kind: 'session', title: 'Codex', data: { pending } };
    store.openTab('/ws/a', tab, { focus: true });
    const el = document.createElement('div');
    document.body.append(el);
    const dispose = render(() => <SessionBody tab={tab} visible={true} focused={false} kind="session" />, el);
    await settle();
    failCreate = false;
    expect(JSON.stringify(store.state.workspaces)).not.toContain('t-new');
    expect(store.state.center).toBe('new-session');
    expect(targets[0]).toMatchObject({ create: { prompt: '고쳐 줘', files: ['/x/a b.png'] } });
    expect(store.state.newSessionDraft).toEqual({ workspacePath: '/ws/a', ...pending });
    dispose();
  });
  // 잡는 결함: 새 세션 화면에서 붙인 파일을 세션 id를 받기 전에 복사해 거절되거나 아예 복사하지 않아 첨부 화면에 없고,
  // 하나가 실패하면 세션 탭을 닫는다(spec/02 6.2절).
  it('새 세션의 붙인 파일은 세션 id를 받은 뒤 그 세션의 첨부로 복사하고, 실패해도 탭을 둔다', async () => {
    store.openWorkspace('/ws/a');
    await settle();
    const pending = { harness: 'claude' as const, prompt: '', files: ['/x/a.png', '/x/bad.bin'] };
    const tab = { id: 't-new2', kind: 'session', title: 'Claude', data: { pending } };
    store.openTab('/ws/a', tab, { focus: true });
    const el = document.createElement('div');
    document.body.append(el);
    calls.length = 0;
    const dispose = render(() => <SessionBody tab={tab} visible={true} focused={false} kind="session" />, el);
    await settle();
    expect(calls.filter((c) => c.startsWith('import'))).toEqual(['import /x/a.png new', 'import /x/bad.bin new']);
    expect(JSON.stringify(store.state.workspaces)).toContain('t-new2');
    dispose();
  });
  // 잡는 결함: Finder에서 Shift로 놓은 파일을 첨부로 복사하지 않고 원래 경로를 넣거나, 폴더까지 복사하려 하거나, 복사하지 못한
  // 파일을 조용히 빼먹는다(spec/02 6.3절 파일 끌어 놓기, spec/03 4절 attachment.import).
  it('Finder 파일은 core 첨부로 복사한 @경로, 폴더는 그 경로를 넣고 실패는 안내로 돌려준다', async () => {
    store.openWorkspace('/ws/a');
    sessionList = [{ sessionId: 's3', model: 'claude', running: true, activity: 'idle', title: 'x', cwd: '/ws/a' }];
    const { dispose, setVisible } = mount('s3');
    setVisible(true);
    await settle();
    await store.refreshSessions('/ws/a');
    calls.length = 0;
    const failed = await live.get('t-s3')!.dropFiles(['/x/a.png', '/ws/a/sub', '/x/bad.bin'], [false, true, false]);
    await settle();
    expect(calls.filter((c) => !c.startsWith('focus'))).toEqual(['import /x/a.png s3', 'import /x/bad.bin s3', 'input @/att/a.png @sub ']);
    expect(failed).toContain('bad.bin');
    sessionList = [];
    dispose();
  });

  // 잡는 결함: 파일 트리에서 끌어 온 경로가 `@` 없이, 세션 폴더 안인데 절대 경로로, 빈칸 든 경로가 인용 없이 들어가거나,
  // 워크스페이스 파일을 첨부로 복사한다(spec/02 6.1절).
  it('파일 트리에서 끌어 온 경로는 첨부 없이 세션 폴더 기준 @경로로 넣는다', async () => {
    store.openWorkspace('/ws/a');
    sessionList = [{ sessionId: 's9', model: 'claude', running: true, activity: 'idle', title: 'x', cwd: '/ws/a' }];
    const { dispose, setVisible } = mount('s9');
    setVisible(true);
    await settle();
    await store.refreshSessions('/ws/a');
    calls.length = 0;
    live.get('t-s9')!.insertPaths(['/ws/a/src/x.ts', '/ws/a/my file.md', '/other/y.ts']);
    await settle();
    expect(calls).toEqual(['input @src/x.ts @"my file.md" @/other/y.ts ']);
    sessionList = [];
    dispose();
  });

  // 잡는 결함: 원격 경로가 `ssh://`째 에이전트나 셸에 들어가 그 기기에서 열리지 않는다.
  it('원격 파일은 그 기기 안의 경로로 넣는다', async () => {
    const ws = 'ssh://mini/ws/r';
    store.openWorkspace(ws);
    const { dispose, setVisible } = mount('s10', ws);
    setVisible(true);
    await settle();
    calls.length = 0;
    live.get('t-s10')!.insertPaths([`${ws}/src/x.ts`, 'ssh://mini/other/y.ts']);
    await settle();
    expect(calls).toEqual(['input @/ws/r/src/x.ts @/other/y.ts ']);
    dispose();
  });

  // 잡는 결함: 앱 설정에서 글꼴 크기를 바꿔도 열린 터미널에 전해지지 않아 옛 글자 크기로 남는다.
  it('a changed app font size reaches an open terminal', async () => {
    store.openWorkspace('/ws/a');
    const { dispose, setVisible } = mount('s5');
    setVisible(true);
    await settle();
    app.fonts.length = 0;
    app.listeners.forEach((fn) => fn({ terminal: { fontSize: 18 }, font: 'Menlo' }));
    expect(app.fonts).toEqual([18]);
    dispose();
  });
  // 잡는 결함: 설정에서 그래픽 가속을 꺼도 열린 터미널이 WebGL로 계속 그려 투명한 창에 칸 바탕 얼룩이 남거나, 다시 켜도 돌아오지 않는다.
  it('turning hardware acceleration off or on reaches an open terminal', async () => {
    store.openWorkspace('/ws/a');
    const { dispose, setVisible } = mount('s6');
    setVisible(true);
    await settle();
    expect(app.webgl.at(-1)).toBe(true);
    app.listeners.forEach((fn) => fn({ terminal: { fontSize: 13, gpu: false }, font: 'Menlo' }));
    expect(app.webgl.at(-1)).toBe(false);
    app.listeners.forEach((fn) => fn({ terminal: { fontSize: 13, gpu: true }, font: 'Menlo' }));
    expect(app.webgl.at(-1)).toBe(true);
    dispose();
  });
});
