// 기기가 둘일 때의 경계(ref.ts · client.ts · invoke.ts). Tauri의 invoke와 채널은 가짜다.
import { beforeEach, expect, it, vi } from 'vitest';

type Sent = { command: string; args: Record<string, unknown> };
const sent: Sent[] = [];
const channels = new Map<string, { onmessage(m: unknown): void }>();
/** 기기(이 기기는 빈 글자)와 메서드마다 줄 답. */
const answers: Record<string, unknown> = {};

vi.mock('@tauri-apps/api/core', () => ({
  Channel: class {
    onmessage: (m: unknown) => void = () => undefined;
  },
  invoke: async (command: string, args: Record<string, unknown> = {}) => {
    sent.push({ command, args });
    const device = (args.device as string) ?? '';
    if (command === 'core_link_generation') return 1;
    if (command === 'core_link_subscribe' || command === 'remote_subscribe') {
      channels.set(command === 'remote_subscribe' ? 'remote' : `core:${device}`, args.channel as { onmessage(m: unknown): void });
    }
    if (command === 'core_link_request') {
      const reply = { type: 'reply', reqId: args.reqId, result: answers[`${device}|${args.method}`] ?? {} };
      queueMicrotask(() => channels.get(`core:${device}`)!.onmessage(reply));
    }
    return answers[`${device}|${command}`];
  },
}));

const flush = () => new Promise((r) => setTimeout(r, 0));

async function setup() {
  const client = await import('./client');
  const devices = await import('./devices');
  const { call } = await import('../invoke');
  await devices.startDevices();
  channels.get('remote')!.onmessage({ type: 'state', host: 'mini', state: 'ready' });
  client.openLink('mini');
  await flush();
  return { ...client, call };
}

beforeEach(() => void sent.splice(0));

// 잡는 결함: 두 기기에 같은 경로 · 같은 id의 프로젝트가 있으면 하나로 합쳐지거나, 한쪽에 보낸 요청이 다른 쪽으로 간다.
it('같은 경로와 id를 가진 두 기기의 요청과 이벤트가 섞이지 않는다', async () => {
  const { request, on, call } = await setup();
  const listed = { workspaces: [{ workspacePath: '/w', title: 'w', workspaceId: 'w-1' }] };
  answers['|workspace.list'] = answers['mini|workspace.list'] = listed;
  const here = (await request('workspace.list', {})).workspaces[0];
  const there = (await request('workspace.list', {}, 'mini')).workspaces[0];
  expect([here.workspacePath, here.workspaceId]).toEqual(['/w', 'w-1']);
  expect(there.workspacePath).not.toBe(here.workspacePath);
  expect(there.workspaceId).not.toBe(here.workspaceId);

  answers['mini|session.list'] = [{ sessionId: 's-remote', cwd: '/w' }];
  await request('session.list', { workspaceId: there.workspaceId });
  // 세션은 목록에서 안 기기로 간다.
  await request('session.rename', { sessionId: 's-remote', title: 'x' });
  const requests = sent.filter((s) => s.command === 'core_link_request').map((s) => [s.args.device, s.args.method, s.args.params]);
  expect(requests.slice(-2)).toEqual([
    ['mini', 'session.list', { workspaceId: 'w-1' }],
    ['mini', 'session.rename', { sessionId: 's-remote', title: 'x' }],
  ]);

  const changed: string[] = [];
  on('sessions.changed', (p) => changed.push(p.workspaceId));
  const event = { type: 'event', epoch: 1, method: 'sessions.changed', params: { workspaceId: 'w-1' } };
  channels.get('core:mini')!.onmessage(event);
  channels.get('core:')!.onmessage(event);
  expect(changed).toEqual([there.workspaceId, here.workspaceId]);

  // 백엔드 명령도 같다. 저장소 기준 상대 경로와 파일 내용은 건드리지 않는다.
  answers['mini|git_status'] = { root: '/w', files: [{ path: 'src/a.ts' }] };
  const status = await call('git_status', { cwd: there.workspacePath });
  expect(status).toEqual({ root: there.workspacePath, files: [{ path: 'src/a.ts' }] });
  await call('fs_write', { path: `${there.workspacePath}/a`, content: there.workspacePath });
  expect(sent.at(-1)!.args).toEqual({ device: 'mini', path: '/w/a', content: there.workspacePath });
  await call('fs_write', { path: '/w/a', content: '' });
  expect(sent.at(-1)!.args).toEqual({ path: '/w/a', content: '' });
});

// 잡는 결함: 원격 저장소에서 다른 작업 폴더에 걸린 브랜치를 누르면 이 기기의 같은 경로가 프로젝트로 열린다.
it('브랜치가 걸린 작업 폴더에도 기기를 붙인다', async () => {
  const { wrapIn } = await import('./ref');
  expect(wrapIn('mini', { local: [{ name: 'dev', worktree: '/w/dev' }] })).toEqual({ local: [{ name: 'dev', worktree: 'ssh://mini/w/dev' }] });
});
