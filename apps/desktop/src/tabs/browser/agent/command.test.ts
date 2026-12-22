import { beforeEach, describe, expect, it, vi } from 'vitest';

const f = vi.hoisted(() => ({ dialog: undefined as undefined | { id: string; tab: string; kind: string; message: string }, dialogListeners: new Set<(value: any) => void>(), answerDialog: vi.fn(), input: vi.fn(), shot: vi.fn(), request: vi.fn(), findTab: vi.fn(), apiCall: vi.fn(), readFiles: vi.fn(), gif: vi.fn(), homeDir: vi.fn(), sessions: {} as Record<string, Array<{ sessionId: string; cwd: string }>>, whenOpened: vi.fn(), markReplacing: vi.fn(), setTabData: vi.fn(), navigate: vi.fn(), history: vi.fn(), onEvents: vi.fn(), openAgentTab: vi.fn(), findSessionTab: vi.fn(), workspaces: [] as Array<{ path: string; workspaceId: string }> }));
vi.mock('./dialog', () => ({ dialogOf: () => f.dialog, answerDialog: f.answerDialog, onDialog: (fn: (value: any) => void) => { f.dialogListeners.add(fn); return () => f.dialogListeners.delete(fn); } }));
vi.mock('./approval', () => ({ checkApproval: vi.fn().mockResolvedValue(undefined), originOf: (value: string) => { try { return new URL(value).origin; } catch { return null; } } }));
vi.mock('../api', () => ({ state: vi.fn().mockResolvedValue({ canGoBack: true, canGoForward: true }), onEvents: f.onEvents, input: f.input, shot: f.shot, call: f.apiCall, readFiles: f.readFiles, gif: f.gif, navigate: f.navigate, history: f.history }));
vi.mock('@tauri-apps/api/path', () => ({ homeDir: f.homeDir }));
vi.mock('../../../core/client', () => ({ request: f.request }));
vi.mock('../../../state/actions', () => ({ findTab: f.findTab, newId: () => 'new' }));
vi.mock('../../../state/store', () => ({ state: { workspaces: f.workspaces, sessions: f.sessions }, closeTab: vi.fn(), findSessionTab: f.findSessionTab, setTabData: f.setTabData, openTab: vi.fn(), focusTab: vi.fn() }));
vi.mock('../../../panels/files/roots', () => ({ rootsOf: (path: string) => [path] }));
vi.mock('../live', () => ({ whenOpened: f.whenOpened, markReplacing: f.markReplacing }));
vi.mock('../open', () => ({ openAgentTab: f.openAgentTab }));
vi.mock('../viewport', () => ({ viewportOf: () => ({ kind: 'responsive' }), presetViewport: vi.fn(), setViewport: vi.fn() }));
import { execute, particle, scriptBody } from './command';
import { agentTabId, cut, grant } from './owners';
import { t } from '../../../i18n';
import { checkApproval } from './approval';
import * as api from '../api';
import { summaryOf } from './summary';

const ctx = { sessionId: 's', workspaceId: 'w' };
const id = agentTabId('screen-tab');
const run = (...argv: string[]) => execute({ ...ctx, argv });
beforeEach(() => {
  vi.clearAllMocks();
  f.dialog = undefined; f.dialogListeners.clear(); f.answerDialog.mockResolvedValue(undefined);
  grant('screen-tab', { sessionId: 's' });
  f.findTab.mockReturnValue({ path: '/ws', tab: { id: 'screen-tab', kind: 'browser', data: { address: 'https://example.com' } } });
  f.input.mockResolvedValue(undefined);
  f.whenOpened.mockResolvedValue(undefined);
  f.navigate.mockResolvedValue(undefined);
  f.history.mockResolvedValue(undefined);
  vi.mocked(api.state).mockReset().mockResolvedValue({ url: null, title: '', canGoBack: true, canGoForward: true, loading: false, progress: 1 });
  f.onEvents.mockImplementation((_id: string, cb: (event: unknown) => void) => { queueMicrotask(() => cb({ type: 'load', phase: 'finished', url: '/ws/index.html' })); return () => {}; });
  f.workspaces.splice(0);
  for (const key of Object.keys(f.sessions)) delete f.sessions[key];
  f.homeDir.mockResolvedValue('/home/agent');
  f.readFiles.mockResolvedValue([{ name: 'x', type: '', base64: 'eA==' }]);
  f.apiCall.mockReset().mockResolvedValue('파일을 넣었다.');
  f.gif.mockResolvedValue(null);
  f.openAgentTab.mockReturnValue('new-tab');
  f.findSessionTab.mockReturnValue({ path: '/ws', groupId: 'g' });
  f.shot.mockResolvedValue({ base64: 'AA==', width: 10, height: 20 });
  f.request.mockResolvedValue({ path: '/a.png' });
});
describe('브라우저 명령', () => {
  it('주소로 go는 새 페이지 로드가 끝난 뒤에 돌아온다', async () => {
    // 잡는 결함: navigate만 보내고 바로 '이동했다'를 내서, 다음 명령(또는 back의 승인 검사)이 옛 페이지를 본다.
    let emit: (event: unknown) => void = () => {};
    f.onEvents.mockImplementation((_id: string, cb: (event: unknown) => void) => { emit = cb; return () => {}; });
    let settled = false;
    const pending = run('go', id, 'https://example.com/next').then((r) => { settled = true; return r; });
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(f.navigate).toHaveBeenCalledWith('screen-tab', 'https://example.com/next');
    expect(settled).toBe(false);
    emit({ type: 'load', phase: 'finished', url: 'https://example.com/next' });
    expect((await pending).stdout).toBe('https://example.com/next로 이동했다.');
  });
  it('경고창이 떠 있으면 다른 명령을 막고 dialog로 값을 전달한다', async () => {
    f.dialog = { id: 'd1', tab: 'screen-tab', kind: 'prompt', message: '이름' };
    expect((await run('click', id, '1,2')).stderr).toBe(`agentbridge: ${id}에 경고창이 떠 있다(prompt): "이름". browser dialog로 답한다.`);
    expect(f.input).not.toHaveBeenCalled();
    const blockedBatch = await run('batch', '--json', JSON.stringify([['click', id, '1,2']]));
    expect(blockedBatch.exitCode).toBe(1);
    expect(blockedBatch.stdout).toContain(`agentbridge: ${id}에 경고창이 떠 있다(prompt): "이름". browser dialog로 답한다.`);
    expect(f.shot).not.toHaveBeenCalled();
    const accepted = await run('dialog', id, 'accept', '내용');
    expect(accepted.exitCode).toBe(0);
    expect(accepted.stdout).toBe('경고창에 "내용"로 답했다.');
    expect((await run('dialog', id, 'accept')).stdout).toBe('경고창에 확인으로 답했다.');
    expect(f.answerDialog).toHaveBeenCalledWith('d1', true, '내용');
    const dismissed = await run('dialog', id, 'dismiss');
    expect(dismissed.exitCode).toBe(0);
    expect(dismissed.stdout).toBe('경고창을 취소했다.');
    expect(f.answerDialog).toHaveBeenCalledWith('d1', false, null);
    expect((await run('tabs')).exitCode).toBe(0);
    expect((await run('close', id)).exitCode).toBe(0);
  });
  it('백엔드 동작 도중 뜬 경고창을 기다리지 않고 알린다', async () => {
    f.apiCall.mockImplementation(() => new Promise(() => {}));
    const result = run('js', id, 'alert(1)');
    await vi.waitFor(() => expect(f.apiCall).toHaveBeenCalled());
    const dialog = { id: 'd2', tab: 'screen-tab', kind: 'alert', message: '알림' };
    f.dialog = dialog;
    for (const listener of f.dialogListeners) listener(dialog);
    expect((await result).stdout).toBe('경고창이 떴다(alert): "알림". browser dialog로 답한다.');
  });
  it('사용자가 조작을 끊으면 돌던 명령이 그 자리에서 끝나고 그 탭을 더는 다루지 못한다', async () => {
    // 잡는 결함: 띠의 '조작 끊기'를 눌러도 돌던 명령이 끝까지 돌거나, 끊은 뒤에도 같은 세션이 그 탭을 계속 조작한다(spec/02 6.10절).
    f.apiCall.mockImplementation(() => new Promise(() => {}));
    const result = run('js', id, 'document.title');
    await vi.waitFor(() => expect(f.apiCall).toHaveBeenCalled());
    cut('screen-tab');
    expect(await result).toEqual({ exitCode: 1, stdout: '', stderr: `agentbridge: 사용자가 ${id} 조작을 끊었다.` });
    expect((await run('click', id, '1,2')).stderr).toBe(`agentbridge: ${id}은 이 세션이 다룰 수 있는 탭이 아니다.`);
    expect(f.input).not.toHaveBeenCalled();
  });
  it('경고창이 없는 탭에 답하면 경고창이 없다고 알린다', async () => {
    expect((await run('dialog', id, 'accept')).stderr).toBe(`agentbridge: ${id}에 떠 있는 경고창이 없다.`);
  });
  it('단일 명령과 배치에서 설명을 동작 인자와 분리한다', async () => {
    const single = await run('type', id, 'actual text', '--summary', '사용자에게 보일 설명');
    expect(single.exitCode).toBe(0);
    expect(f.input).toHaveBeenCalledWith('screen-tab', { kind: 'text', text: 'actual text' });
    expect(summaryOf('screen-tab')?.text).toBe('사용자에게 보일 설명');
    await run('read', id);
    expect(summaryOf('screen-tab')?.text).toBe('사용자에게 보일 설명');
    const batch = await run('batch', '--json', JSON.stringify([['type', id, 'batch text', '--summary', '배치 설명'], ['click', id, '4,5', '--summary', '누르는 중']]));
    expect(batch.exitCode).toBe(0);
    expect(summaryOf('screen-tab')?.text).toBe('누르는 중');
    await run('type', id, 'clear');
    expect(summaryOf('screen-tab')).toBeUndefined();
    expect(f.input).toHaveBeenCalledWith('screen-tab', { kind: 'text', text: 'batch text' });
    expect(f.input).toHaveBeenCalledWith('screen-tab', expect.objectContaining({ kind: 'click', x: 4, y: 5 }));
    expect((await run('read', id, '--summary', '지원하지 않는 설명')).exitCode).toBe(2);
  });
  it('승인을 기다리는 동안 출처가 바뀌면 바뀐 출처도 확인한다', async () => {
    const status = (url: string) => ({ url, title: '', canGoBack: false, canGoForward: false, loading: false, progress: 1 });
    vi.mocked(api.state).mockResolvedValueOnce(status('https://example.com')).mockResolvedValueOnce(status('https://other.example')).mockResolvedValueOnce(status('https://other.example'));
    await run('read', id);
    expect(vi.mocked(checkApproval).mock.calls.map((call) => call[2])).toEqual(['https://example.com', 'https://other.example']);
  });
  it('go와 open은 승인 전 이동하지 않고 거부 결과를 돌린다', async () => {
    f.workspaces.push({ path: '/ws', workspaceId: 'w' });
    let reject!: (error: Error) => void;
    vi.mocked(checkApproval).mockImplementationOnce(() => new Promise((_, fail) => { reject = fail; }));
    const go = run('go', id, 'https://other.example/path');
    await vi.waitFor(() => expect(checkApproval).toHaveBeenCalled());
    expect(f.navigate).not.toHaveBeenCalled();
    reject(new Error('https://other.example는 사용자가 허용하지 않았다.'));
    expect((await go).stderr).toContain('https://other.example는 사용자가 허용하지 않았다.');
    vi.mocked(checkApproval).mockRejectedValueOnce(new Error('https://other.example는 사용자가 허용하지 않았다.'));
    const opened = await run('open', 'https://other.example/path');
    expect(opened.stderr).toContain('https://other.example는 사용자가 허용하지 않았다.');
    expect(f.openAgentTab).toHaveBeenCalledWith('/ws', 'g', '');
    expect(f.setTabData).not.toHaveBeenCalled();
  });
  it('같은 문서의 기록 이동도 바뀐 주소에서 승인을 확인한다', async () => {
    vi.useFakeTimers();
    try {
      const status = (url: string) => ({ url, title: '', canGoBack: true, canGoForward: true, loading: false, progress: 1 });
      vi.mocked(api.state).mockResolvedValueOnce(status('https://example.com/a')).mockResolvedValue(status('https://example.com/b'));
      f.onEvents.mockImplementation(() => () => {});
      const result = run('go', id, 'back');
      await vi.advanceTimersByTimeAsync(10_001);
      expect((await result).exitCode).toBe(0);
      expect(vi.mocked(checkApproval).mock.calls[0][2]).toBe('https://example.com/b');
    } finally { vi.useRealTimers(); }
  });
  it('뒤로 갈 기록이 없어도 현재 출처를 확인한다', async () => {
    vi.mocked(api.state).mockResolvedValueOnce({ url: 'https://example.com', title: '', canGoBack: false, canGoForward: false, loading: false, progress: 1 });
    await run('go', id, 'back');
    expect(checkApproval).toHaveBeenCalledWith('screen-tab', 's', 'https://example.com', false, expect.any(Number));
  });
  // 잡는 결함: 같은 탭에서 같은 밀리초에 찍은 사진과 배치 실패 사진이 같은 첨부를 덮어쓴다.
  it('화면 사진과 GIF에 탭과 시각을 넣고 같은 밀리초에도 이름을 구별한다', async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date(2026, 11, 20, 17, 8, 12, 345));
      await run('shot', id);
      await run('shot', id);
      f.gif.mockResolvedValueOnce('AA==');
      await run('gif', id, 'export');
      f.input.mockRejectedValueOnce(new Error('실패'));
      await run('batch', '--json', JSON.stringify([['type', id, 'bad']]));
      const names = f.request.mock.calls.map((call) => call[1].name as string);
      expect(names).toHaveLength(4);
      expect(new Set(names).size).toBe(4);
      for (const name of names) expect(name).toMatch(new RegExp(`^browser-${id}-20261220-170812-345-\\d+\\.(png|gif)$`));
      expect(names[2]).toMatch(/\.gif$/);
      expect(names[3]).toMatch(/\.png$/);
    } finally { vi.useRealTimers(); }
  });
  // 잡는 결함: WebKit의 일반 Error 접두사가 격리 공간 오류의 사용자 문구에 남는다.
  it('스크립트의 Error 접두사만 없애고 TypeError는 보존한다', async () => {
    f.apiCall.mockRejectedValueOnce(new Error('스크립트 오류: Error: ref_99 요소가 없다.'))
      .mockRejectedValueOnce(new Error('스크립트 오류: TypeError: 잘못된 값'));
    expect((await run('read', id)).stderr).toBe('agentbridge: ref_99 요소가 없다.');
    expect((await run('read', id)).stderr).toBe('agentbridge: TypeError: 잘못된 값');
  });
  // 잡는 결함: 상대 파일을 앱의 작업 폴더 기준으로 열거나 홈·절대 경로를 세션 폴더에 붙인다.
  it('upload와 drop의 파일 경로를 세션 작업 폴더와 홈 기준으로 푼다', async () => {
    f.sessions['/ws'] = [{ sessionId: 'other', cwd: '/wrong' }, { sessionId: 's', cwd: '/work/tree' }];
    const paths = ['dir/a.png', '~/b.txt', '/tmp/c.bin'];
    expect((await run('upload', id, 'ref_1', ...paths)).exitCode).toBe(0);
    expect((await run('drop', id, '1,2', ...paths)).exitCode).toBe(0);
    expect(f.readFiles).toHaveBeenCalledTimes(2);
    expect(f.readFiles).toHaveBeenCalledWith(['/work/tree/dir/a.png', '/home/agent/b.txt', '/tmp/c.bin'], '');
    expect(f.apiCall).toHaveBeenCalledWith('screen-tab', 'agent', 'return __ab.setFiles(o.ref, o.files)', expect.anything());
    expect(f.apiCall).toHaveBeenCalledWith('screen-tab', 'agent', 'return __ab.dropFiles(o.x, o.y, o.files)', expect.anything());
  });
  // 잡는 결함: 세션을 찾지 못했을 때 상대 경로를 앱의 폴더에서 읽는다.
  it('세션 작업 폴더가 없으면 상대 경로를 거절한다', async () => {
    const result = await run('upload', id, 'ref_1', 'a.png');
    expect(result.exitCode).toBe(1);
    expect(result.stderr).toBe('agentbridge: a.png: 세션 작업 폴더를 알 수 없어 상대 경로를 풀지 못했다.');
    expect(f.readFiles).not.toHaveBeenCalled();
    expect((await run('upload', id, 'ref_1', '/tmp/a.png', '~/b.txt')).exitCode).toBe(0);
  });
  // 잡는 결함: 잘못된 인자에서 명령 이름만 보여 올바른 인자를 알 수 없다.
  it('동작별 전체 사용법과 모르는 동작의 목록을 낸다', async () => {
    expect((await run('click', id)).stderr).toBe('사용법: agentbridge browser click <탭> <x,y | ref_N> [--right] [--count 2 | 3] [--mods <키>]');
    const unknown = await run('unknown');
    expect(unknown.exitCode).toBe(2);
    expect(unknown.stderr).toContain('사용법: agentbridge browser <동작>\n\n  tabs — 다룰 수 있는 탭\n');
    expect(unknown.stderr).toContain('  viewport <탭> <크기> [--color-scheme light | dark | system] — 뷰포트와 화면 모드\n');
    expect(unknown.stderr).toContain('  batch --json <동작 목록> — 여러 동작을 차례로\n');
  });
  // 잡는 결함: GIF 조작 성공 시 동작 이름만 보이거나 저장 경로의 용도를 알 수 없다.
  it('GIF 조작 결과를 한 줄로 출력한다', async () => {
    expect((await run('gif', id, 'start')).stdout).toBe('녹화를 시작했다.');
    expect((await run('gif', id, 'stop')).stdout).toBe('녹화를 멈췄다.');
    expect((await run('gif', id, 'clear')).stdout).toBe('녹화를 비웠다.');
    f.gif.mockResolvedValueOnce('AA==');
    expect((await run('gif', id, 'export')).stdout).toBe('GIF: /a.png');
  });
  // 잡는 결함: 백그라운드 웹뷰가 준비되기 전에 페이지 명령을 보낸다.
  it('웹뷰가 열릴 때까지 기다린 후 실행한다', async () => {
    let release!: () => void;
    f.whenOpened.mockReturnValue(new Promise<void>((resolve) => { release = resolve; }));
    const pending = run('type', id, 'hi');
    expect(f.whenOpened).toHaveBeenCalledWith('screen-tab', 10_000);
    expect(f.input).not.toHaveBeenCalled();
    release();
    expect((await pending).exitCode).toBe(0);
    expect(f.input).toHaveBeenCalledTimes(1);
  });
  // 잡는 결함: 죽은 웹뷰에 동작을 보내거나 내부 오류를 사용자에게 그대로 노출한다.
  it('웹뷰 준비 실패를 탭 오류로 돌린다', async () => {
    f.whenOpened.mockRejectedValue(new Error('dead'));
    const result = await run('read', id);
    expect(result.exitCode).toBe(1);
    expect(result.stderr).toBe(`agentbridge: ${id} 탭의 페이지를 열지 못했다.`);
    expect(f.apiCall).not.toHaveBeenCalled();
  });
  // 잡는 결함: 빈 탭에서 아직 없는 웹뷰에 navigate를 보내거나 다른 페이지 명령을 허용한다.
  it('빈 탭은 go로 주소를 설정하고 웹뷰를 기다린다', async () => {
    f.findTab.mockReturnValue({ path: '/ws', tab: { id: 'screen-tab', kind: 'browser', data: { address: '' } } });
    expect((await run('read', id)).stderr).toBe(`agentbridge: ${id} 탭에 열린 페이지가 없다. browser go로 주소를 연다.`);
    expect(f.whenOpened).not.toHaveBeenCalled();
    const result = await run('go', id, 'example.com');
    expect(result.exitCode).toBe(0);
    expect(f.setTabData).toHaveBeenCalledWith('screen-tab', { address: 'https://example.com' });
    expect(f.whenOpened).toHaveBeenCalledWith('screen-tab', 10_000);
    expect(f.navigate).not.toHaveBeenCalled();
  });
  it('워크스페이스 HTML로 이동하고 새 웹뷰를 기다린다', async () => {
    const result = await run('go', id, 'index.html');
    expect(result.exitCode).toBe(0);
    expect(f.setTabData).toHaveBeenCalledWith('screen-tab', { address: '/ws/index.html' });
    expect(f.markReplacing).toHaveBeenCalledWith('screen-tab');
    expect(f.whenOpened).toHaveBeenCalledTimes(2);
    expect(f.navigate).not.toHaveBeenCalled();
  });
  it('워크스페이스 HTML을 새 탭으로 연다', async () => {
    f.workspaces.push({ path: '/ws', workspaceId: 'w' });
    const result = await run('open', '/ws/index.html');
    expect(result.exitCode).toBe(0);
    expect(f.openAgentTab).toHaveBeenCalledWith('/ws', 'g', '');
    expect(f.setTabData).toHaveBeenCalledWith('new-tab', { address: '/ws/index.html' });
  });
  it('워크스페이스 HTML 탭도 웹뷰를 기다려 조작하고 기록으로 이동한다', async () => {
    f.findTab.mockReturnValue({ path: '/ws', tab: { id: 'screen-tab', kind: 'browser', data: { address: '/ws/index.html' } } });
    expect((await run('read', id)).exitCode).toBe(0);
    expect(f.whenOpened).toHaveBeenCalledWith('screen-tab', 10_000);
    expect(f.apiCall).toHaveBeenCalled();
    expect((await run('go', id, 'back')).stdout).toBe('뒤로 갔다.');
    expect((await run('go', id, 'forward')).stdout).toBe('앞으로 갔다.');
    expect(f.history).toHaveBeenCalledWith('screen-tab', -1);
    expect((await run('go', id, 'https://example.com/next')).exitCode).toBe(0);
    expect(f.setTabData).toHaveBeenCalledWith('screen-tab', { address: 'https://example.com/next' });
  });
  it('소유한 파일 탭의 주소를 파일 경로 그대로 표시한다', async () => {
    f.workspaces.push({ path: '/ws', workspaceId: 'w', groups: { g: { tabs: [{ id: 'screen-tab', kind: 'browser', title: '', data: { address: '/ws/report.html' } }] } } } as typeof f.workspaces[number]);
    expect((await run('tabs')).stdout).toContain(`${id} report.html — /ws/report.html`);
  });
  it('워크스페이스 밖의 HTML을 열거나 이동하지 않는다', async () => {
    f.workspaces.push({ path: '/ws', workspaceId: 'w' });
    expect((await run('open', '/outside/a.html')).stderr).toBe(`agentbridge: ${t('browser.err.outside')}`);
    expect((await run('go', id, '/outside/a.html')).stderr).toBe(`agentbridge: ${t('browser.err.outside')}`);
    expect(f.openAgentTab).not.toHaveBeenCalled();
    expect(f.setTabData).not.toHaveBeenCalled();
  });
  // 잡는 결함: 범위 밖 값과 모르는 선택지를 동작으로 보낸다.
  it('틀린 인자를 사용법과 종료 코드 2로 거절한다', async () => {
    for (const argv of [['key', id, 'Enter', '--repeat', '101'], ['scroll', id, '1,2', 'diagonal'], ['gif', id, 'pause'], ['wait', '11']]) {
      const result = await run(...argv);
      expect(result.exitCode).toBe(2); expect(result.stderr).toMatch(/^사용법: agentbridge browser /);
    }
    expect(f.input).not.toHaveBeenCalled();
  });
  // 잡는 결함: 닫힌 탭과 남의 탭을 같은 오류로 처리한다.
  it('소유하지 않은 탭과 닫힌 탭을 구별한다', async () => {
    grant('screen-tab', { sessionId: 'other' });
    expect((await run('close', id)).stderr).toContain(`${id}은 이 세션이 다룰 수 있는 탭이 아니다.`);
    f.findTab.mockReturnValue(null);
    expect((await run('close', id)).stderr).toContain(`${id} 탭이 없다.`);
  });
  // 잡는 결함: 배치가 실패 뒤에도 다음 동작을 실행하거나 사진과 경고를 빠뜨린다.
  it('배치는 첫 실패에서 멈추고 앞 출력과 화면 사진을 낸다', async () => {
    f.input.mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error('실패'));
    const result = await run('batch', '--json', JSON.stringify([['type', id, 'hi'], ['type', id, 'bad'], ['type', id, 'later']]));
    expect(result.exitCode).toBe(1); expect(f.input).toHaveBeenCalledTimes(2);
    expect(result.stdout).toContain('"hi"를 입력했다.'); expect(result.stdout).toContain('agentbridge: 실패');
    expect(result.stdout).toContain('화면 사진: /a.png (10x20)'); expect(result.stdout).toContain('앞의 동작은 이미 돌았다. 되풀이하지 않는다.');
  });
  // 잡는 결함: 중첩 배치가 일부 동작을 이미 실행한 뒤 거절된다.
  it('중첩 배치를 사전에 거절한다', async () => {
    expect((await run('batch', '--json', JSON.stringify([['type', id, 'hi'], ['batch', '--json', '[]']]))).exitCode).toBe(2);
    expect(f.input).not.toHaveBeenCalled();
  });
  // 잡는 결함: 마지막 문장이 선언인 코드를 return 식으로 바꾸거나 await 식의 값을 버린다.
  it('마지막 식만 반환하며 최상위 await를 보존한다', () => {
    expect(scriptBody('const x = 1; x + 2;')).toBe('const x = 1; return (x + 2);');
    expect(scriptBody('const x = 1;')).toBe('const x = 1;');
    expect(scriptBody('await Promise.resolve(3)')).toBe('return (await Promise.resolve(3));');
  });
  // 잡는 결함: 전송에서 null로 바뀐 undefined를 실제 null과 구별하지 못한다.
  it('undefined와 null을 구별해 출력한다', async () => {
    f.apiCall.mockResolvedValueOnce({ isUndefined: true, value: null }).mockResolvedValueOnce({ isUndefined: false, value: null });
    expect((await run('js', id, 'void 0')).stdout).toBe('undefined');
    expect((await run('js', id, 'null')).stdout).toBe('null');
  });
  it('본문 길이 제한을 주지 않으면 인자 없이 본문을 읽는다', async () => {
    f.apiCall.mockResolvedValueOnce('본문');
    expect((await run('text', id)).stdout).toBe('본문');
    expect(f.apiCall).toHaveBeenCalledWith('screen-tab', 'agent', 'return __ab.text()', {});
  });
  // 잡는 결함: 받침이 있는 말과 없는 말에 같은 목적격 조사를 붙인다.
  it('목적격 조사를 받침에 맞춘다', () => {
    expect(particle('ref_3')).toBe('을'); expect(particle('hello')).toBe('를'); expect(particle('사과')).toBe('를'); expect(particle('값')).toBe('을');
  });
});
