// core의 notice를 VS Code 알림으로 — 같은 알림은 한 번, 끈 종류는 보이지 않고, 단추는 notice.action으로 간다.
import { strict as assert } from 'assert';
import * as vscode from 'vscode';
import type { NoticeEvent } from '@agentbridge/ui/protocol';
import { init, planNotice, showNotice, openSidebarOnFirstRun } from '../src/core/notifications';
import { fakeCore } from './fakeCoreApi';

const notice = (over: Partial<NoticeEvent> = {}): NoticeEvent => ({ noticeId: 'n1', kind: 'hook-failed', message: '훅 설치 실패', ...over });

describe('notifications.planNotice', () => {
  const none = new Set<string>();
  it('core 문구에 접두를 붙이고 종류별 수준을 정한다', () => {
    assert.equal(planNotice(notice(), none, () => false)?.message, 'AgentBridge: 훅 설치 실패');
    assert.equal(planNotice(notice({ kind: 'recovery-failed' }), none, () => false)?.level, 'error');
    assert.equal(planNotice(notice({ kind: 'orphan-trees-cleaned' }), none, () => false)?.level, 'info');
  });
  it('이미 본 알림과 끈 종류는 보이지 않는다', () => {
    assert.equal(planNotice(notice(), new Set(['n1']), () => false), undefined);
    assert.equal(planNotice(notice({ kind: 'codex-hooks-trust' }), none, (k) => k === 'codex-hooks-trust'), undefined);
  });
  it("'다시 보지 않기'는 codex 훅 신뢰 안내에만 붙는다", () => {
    assert.equal(planNotice(notice({ kind: 'codex-hooks-trust' }), none, () => false)?.mutable, true);
    assert.equal(planNotice(notice({ kind: 'hook-failed' }), none, () => false)?.mutable, false);
  });
});

describe('notifications.showNotice', () => {
  const win = vscode.window as unknown as Record<string, (...a: unknown[]) => Promise<string | undefined>>;
  const real = { w: win.showWarningMessage, i: win.showInformationMessage };
  let shown: unknown[][];
  let answer: string | undefined;
  let store: Map<string, unknown>;
  beforeEach(() => {
    shown = [];
    answer = undefined;
    store = new Map();
    init({ get: (k: string, d?: unknown) => (store.has(k) ? store.get(k) : d), update: async (k: string, v: unknown) => { store.set(k, v); } } as never);
    win.showWarningMessage = async (...a) => { shown.push(a); return answer; };
    win.showInformationMessage = async (...a) => { shown.push(a); return answer; };
  });
  afterEach(() => { win.showWarningMessage = real.w; win.showInformationMessage = real.i; });

  it('단추를 누르면 notice.action으로 core에 알린다', async () => {
    const core = fakeCore({ 'notice.action': () => ({}) });
    answer = '다시 설치';
    await showNotice(notice({ actions: [{ id: 'reinstall', label: '다시 설치' }] }), core.api, async () => undefined);
    assert.deepEqual(shown[0].slice(1), ['다시 설치']);
    assert.deepEqual(core.calls[0], { method: 'notice.action', params: { noticeId: 'n1', actionId: 'reinstall' } });
  });

  it('같은 알림 id는 두 번 보이지 않는다', async () => {
    const core = fakeCore();
    await showNotice(notice({ noticeId: 'dup' }), core.api, async () => undefined);
    await showNotice(notice({ noticeId: 'dup' }), core.api, async () => undefined);
    assert.equal(shown.length, 1);
  });

  it("'다시 보지 않기'를 누르면 그 종류를 전역 상태에 기억해 다음부터 보이지 않는다", async () => {
    const core = fakeCore();
    answer = "Don't show again";
    await showNotice(notice({ noticeId: 'a', kind: 'codex-hooks-trust' }), core.api, async () => undefined);
    assert.equal(store.get('notify.muted.codex-hooks-trust'), true);
    await showNotice(notice({ noticeId: 'b', kind: 'codex-hooks-trust' }), core.api, async () => undefined);
    assert.equal(shown.length, 1);
  });

  it('설정 파일 문제 알림의 단추는 설정 파일을 편집기로 연다', async () => {
    const core = fakeCore({ 'notice.action': () => ({}) });
    let opened = 0;
    answer = '파일 열기';
    await showNotice(
      notice({ noticeId: 'settings-1', kind: 'settings-invalid', actions: [{ id: 'open', label: '파일 열기' }] }),
      core.api,
      async () => { opened += 1; },
    );
    assert.equal(opened, 1);
  });
});

describe('notifications.openSidebarOnFirstRun', () => {
  it('처음 한 번만 사이드바를 연다', () => {
    const opened: unknown[][] = [];
    const cmds = vscode.commands as unknown as { executeCommand: (...a: unknown[]) => Promise<unknown> };
    const real = cmds.executeCommand;
    cmds.executeCommand = async (...a) => { opened.push(a); return undefined; };
    const store = new Map<string, unknown>();
    init({ get: (k: string, d?: unknown) => (store.has(k) ? store.get(k) : d), update: async (k: string, v: unknown) => { store.set(k, v); } } as never);
    try {
      openSidebarOnFirstRun();
      openSidebarOnFirstRun();
      assert.deepEqual(opened, [['agentbridge.sessions.focus']]);
    } finally {
      cmds.executeCommand = real;
    }
  });
});
