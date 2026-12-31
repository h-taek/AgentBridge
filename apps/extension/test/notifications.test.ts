// core의 notice를 VS Code 알림으로 — 같은 알림은 한 번, 끈 종류는 보이지 않고, 단추는 notice.action으로 간다.
import { strict as assert } from 'assert';
import * as vscode from 'vscode';
import type { NoticeEvent } from '@ergane/ui/protocol';
import { init, planNotice, showNotice, openSidebarOnFirstRun } from '../src/core/notifications';
import { fakeCore } from './fakeCoreApi';

const notice = (over: Partial<NoticeEvent> = {}): NoticeEvent => ({ noticeId: 'n1', kind: 'hook-failed', message: '훅 설치 실패', ...over });

describe('notifications.planNotice', () => {
  const none = new Set<string>();
  it('core 문구에 접두를 붙이고 종류별 수준을 정한다', () => {
    assert.equal(planNotice(notice(), none, () => false, 'en')?.message, 'Ergane: 훅 설치 실패');
    assert.equal(planNotice(notice({ kind: 'recovery-failed' }), none, () => false, 'en')?.level, 'error');
    assert.equal(planNotice(notice({ kind: 'orphan-trees-cleaned' }), none, () => false, 'en')?.level, 'info');
  });
  it('하니스를 못 찾았거나 이름 넣기에 실패한 알림은 경고로 보인다(옛 동작: showWarningMessage)', () => {
    assert.equal(planNotice(notice({ kind: 'cli-not-found' }), none, () => false, 'en')?.level, 'warn');
    assert.equal(planNotice(notice({ kind: 'rename-failed' }), none, () => false, 'en')?.level, 'warn');
  });
  it('화면이 모르는 종류의 알림도 core 문구를 그대로 보인다', () => {
    const plan = planNotice(notice({ kind: 'kind-from-newer-core' as never, message: '새 종류' }), none, () => false, 'en');
    assert.deepEqual(plan, { level: 'info', message: 'Ergane: 새 종류', actions: [] });
  });
  it('이미 본 알림과 끈 종류는 보이지 않는다', () => {
    assert.equal(planNotice(notice(), new Set(['n1']), () => false, 'en'), undefined);
    assert.equal(planNotice(notice({ kind: 'codex-hooks-trust' }), none, (k) => k === 'codex-hooks-trust', 'en'), undefined);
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
    answer = 'Reinstall';
    await showNotice(notice({ actions: [{ id: 'reinstall', label: '다시 설치' }] }), core.api, async () => undefined);
    assert.deepEqual(shown[0].slice(1), ['Reinstall']);
    assert.deepEqual(core.calls[0], { method: 'notice.action', params: { noticeId: 'n1', actionId: 'reinstall' } });
  });

  it('같은 연결에서 번호가 거꾸로 와도(notice-3 뒤 notice-1, core는 키 순으로 다시 보낸다) 앞 알림의 단추는 그대로 core에 간다', async () => {
    const core = fakeCore({ 'notice.action': () => ({}) });
    let press: (v: string) => void = () => undefined;
    win.showWarningMessage = (...a) => { shown.push(a); return new Promise((r) => { press = r as never; }) as never; };
    const pending = showNotice(
      notice({ noticeId: 'notice-3', kind: 'hook-failed', actions: [{ id: 'reinstall', label: '다시 설치' }] }),
      core.api,
      async () => undefined,
    );
    const first = press;
    win.showWarningMessage = async (...a) => { shown.push(a); return undefined; };
    await showNotice(notice({ noticeId: 'notice-1', kind: 'hook-failed' }), core.api, async () => undefined);
    first('Reinstall');
    await pending;
    assert.equal(shown.length, 2);
    assert.deepEqual(core.calls, [{ method: 'notice.action', params: { noticeId: 'notice-3', actionId: 'reinstall' } }]);
  });

  it("'다시 보지 않기'를 저장하는 사이 알림을 낸 연결이 끝나면 notice.action을 새 연결로 보내지 않는다", async () => {
    const core = fakeCore({ 'notice.action': () => ({}) });
    let saved: () => void = () => undefined;
    init({ get: () => undefined, update: () => new Promise<void>((r) => { saved = r; }) } as never);
    answer = 'Don’t show again';
    const pending = showNotice(
      notice({ noticeId: 'notice-5', kind: 'codex-hooks-trust', actions: [{ id: 'mute', label: '다시 보지 않기' }] }),
      core.api,
      async () => undefined,
    );
    for (let i = 0; i < 3; i++) await new Promise((r) => setImmediate(r));
    core.disconnect();
    saved();
    await pending;
    assert.equal(core.calls.length, 0);
  });

  it('알림을 낸 연결이 끊긴 뒤 누른 옛 알림의 단추는 새 연결로 notice.action을 보내지 않는다', async () => {
    const core = fakeCore({ 'notice.action': () => ({}) });
    let press: (v: string) => void = () => undefined;
    win.showWarningMessage = (...a) => { shown.push(a); return new Promise((r) => { press = r as never; }) as never; };
    const pending = showNotice(
      notice({ noticeId: 'notice-9', kind: 'hook-failed', actions: [{ id: 'reinstall', label: '다시 설치' }] }),
      core.api,
      async () => undefined,
    );
    core.disconnect();
    press('Reinstall');
    await pending;
    assert.equal(core.calls.length, 0);
  });

  it('같은 알림 id는 두 번 보이지 않는다', async () => {
    const core = fakeCore();
    await showNotice(notice({ noticeId: 'dup' }), core.api, async () => undefined);
    await showNotice(notice({ noticeId: 'dup' }), core.api, async () => undefined);
    assert.equal(shown.length, 1);
  });

  const trust = (noticeId: string) =>
    notice({ noticeId, kind: 'codex-hooks-trust', actions: [{ id: 'mute', label: '다시 보지 않기' }] });

  it("core가 준 '다시 보지 않기' 단추 하나로 core에 알리고 그 종류를 전역 상태에도 남긴다 — 화면이 단추를 더 붙이지 않는다", async () => {
    const core = fakeCore({ 'notice.action': () => ({}) });
    answer = 'Don’t show again';
    await showNotice(trust('a'), core.api, async () => undefined);
    assert.deepEqual(shown[0].slice(1), ['Don’t show again'], '단추는 core가 준 하나뿐이다');
    assert.deepEqual(core.calls[0], { method: 'notice.action', params: { noticeId: 'a', actionId: 'mute' } });
    assert.equal(store.get('notify.muted.codex-hooks-trust'), true);
    await showNotice(trust('b'), core.api, async () => undefined);
    assert.equal(shown.length, 1, '끈 종류는 다시 보이지 않는다');
  });

  it('연결이 끝난 뒤(새 core 연결)에는 같은 번호(notice-1)의 알림도 다시 보인다', async () => {
    const core = fakeCore();
    await showNotice(notice({ noticeId: 'notice-1', kind: 'hook-failed' }), core.api, async () => undefined);
    await showNotice(notice({ noticeId: 'notice-1', kind: 'hook-failed' }), core.api, async () => undefined);
    assert.equal(shown.length, 1);
    core.disconnect();
    await showNotice(notice({ noticeId: 'notice-1', kind: 'hook-failed' }), core.api, async () => undefined);
    assert.equal(shown.length, 2);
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
      assert.deepEqual(opened, [['ergane.sessions.focus']]);
    } finally {
      cmds.executeCommand = real;
    }
  });
});

describe('l10n 번들', () => {
  const read = (f: string) => JSON.parse(require('fs').readFileSync(require('path').join(__dirname, '..', 'l10n', f), 'utf8')) as Record<string, string>;
  it('영어와 한국어 번들의 키가 같다', () => {
    assert.deepEqual(Object.keys(read('bundle.l10n.ko.json')).sort(), Object.keys(read('bundle.l10n.json')).sort());
  });
  it('닫기 확인 설명은 spec/02 2.2절 문구다', () => {
    assert.equal(read('bundle.l10n.ko.json')['Closing ends the session and stops the work in progress.'], '닫으면 세션이 종료되고 진행 중인 작업이 중단됩니다.');
  });
  it('옛 소유권 안내 키는 없다', () => {
    const ko = read('bundle.l10n.ko.json');
    for (const k of Object.keys(ko)) assert.equal(k.includes('This session is in use by'), false);
    assert.equal('the desktop app' in ko, false);
    assert.equal('the other extension' in ko, false);
  });
});
