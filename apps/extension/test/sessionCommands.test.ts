// 이름 바꾸기·삭제 명령 — 세션 탭 위 목록과 사이드바가 같은 명령을 부르므로 확인 창과 삭제 경로는 여기 한 곳이다.
import { strict as assert } from 'assert';
import * as vscode from 'vscode';
import { deleteSessionCommand, renameSessionCommand } from '../src/views/sessionCommands';
import { fakeCore, listItem } from './fakeCoreApi';

describe('sessionCommands', () => {
  const win = vscode.window as unknown as Record<string, (...a: unknown[]) => Promise<unknown>>;
  const real = { w: win.showWarningMessage, i: win.showInputBox, e: win.showErrorMessage };
  let warned: unknown[][];
  let answer: string | undefined;
  let input: string | undefined;
  let errors: string[];
  beforeEach(() => {
    warned = [];
    errors = [];
    answer = 'Delete';
    input = undefined;
    win.showWarningMessage = async (...a) => { warned.push(a); return answer; };
    win.showInputBox = async () => input;
    win.showErrorMessage = async (m) => { errors.push(String(m)); return undefined; };
  });
  afterEach(() => { win.showWarningMessage = real.w; win.showInputBox = real.i; win.showErrorMessage = real.e; });

  const impl = (extra: Parameters<typeof fakeCore>[0] = {}): Parameters<typeof fakeCore>[0] => ({
    'session.list': () => [listItem('main', { title: 'Main' }), listItem('sub', { title: 'Sub', parentSessionId: 'main' })],
    'session.delete': () => ({}),
    'session.rename': () => ({}),
    ...extra,
  });

  it('삭제 확인 창은 하니스에서도 다시 열 수 없게 된다고 알리고, 확인하면 session.delete를 부른다', async () => {
    const core = fakeCore(impl());
    await deleteSessionCommand(core.api, { sessionId: 'sub' });
    const [message, options] = warned[0] as [string, { modal: boolean; detail: string }];
    assert.match(message, /Delete sub-session "Sub"/);
    assert.equal(options.modal, true);
    assert.match(options.detail, /no longer be reopened in the harness/);
    assert.deepEqual(core.calls.find((c) => c.method === 'session.delete')?.params, { sessionId: 'sub' });
  });

  it('메인 세션은 지워질 서브 이름을 함께 알린다', async () => {
    const core = fakeCore(impl());
    await deleteSessionCommand(core.api, { sessionId: 'main' });
    assert.match(warned[0][0] as string, /Its sub-session "Sub" will also be removed/);
  });

  it('확인하지 않으면 아무것도 지우지 않는다', async () => {
    answer = undefined;
    const core = fakeCore(impl());
    await deleteSessionCommand(core.api, { sessionId: 'main' });
    assert.equal(core.calls.some((c) => c.method === 'session.delete'), false);
  });

  it('삭제가 거절되면 사유를 오류로 알린다', async () => {
    const core = fakeCore(impl({ 'session.delete': () => { throw new Error('agy 대화를 다른 곳에서 쓰고 있다'); } }));
    await deleteSessionCommand(core.api, { sessionId: 'main' });
    assert.match(errors[0], /agy 대화를 다른 곳에서 쓰고 있다/);
  });

  it('이름 바꾸기는 입력받은 이름을 session.rename으로 보낸다', async () => {
    input = '  새 이름 ';
    const core = fakeCore(impl());
    await renameSessionCommand(core.api, { sessionId: 'main' });
    assert.deepEqual(core.calls.find((c) => c.method === 'session.rename')?.params, { sessionId: 'main', title: '새 이름' });
  });

  it('입력을 취소하면 보내지 않고, session.list 한 줄을 인자로 줘도 받는다', async () => {
    const core = fakeCore(impl());
    await renameSessionCommand(core.api, listItem('main') as never);
    assert.equal(core.calls.some((c) => c.method === 'session.rename'), false);
  });
});
