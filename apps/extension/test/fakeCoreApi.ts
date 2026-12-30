// 화면 시험용 가짜 CoreApi. 요청은 이름으로 넘긴 함수가 답하고(없으면 시험이 실패하게 던진다), 이벤트는 emit으로 직접 쏜다.
import type { MethodName, RequestParams, RequestResult, HostWorkspace } from '@ergane/ui/protocol';
import type { CoreApi } from '../src/core/coreApi';
import { CoreRequestError, type ConnectedInfo, type EventMethod, type EventParams } from '../src/core/coreClient';

type Impl = { [M in MethodName]?: (params: RequestParams<M>) => RequestResult<M> | Promise<RequestResult<M>> };

export interface FakeCore {
  api: CoreApi;
  /** 요청 기록(이름, 인자). */
  calls: Array<{ method: string; params: unknown }>;
  emit<M extends EventMethod>(method: M, params?: EventParams<M>): void;
  connect(info?: Partial<ConnectedInfo>): void;
  /** onConnected로 알린 연결이 끝났다(onDisconnected). */
  disconnect(): void;
}

export function fakeCore(impl: Impl = {}, workspace: HostWorkspace | undefined = { path: '/repo', workspaceId: 'w1' }): FakeCore {
  const calls: FakeCore['calls'] = [];
  const handlers = new Map<string, Array<(p: unknown) => void>>();
  const connected: Array<(i: ConnectedInfo) => void> = [];
  const lost: Array<() => void> = [];
  // 연결 번호. disconnect()가 연결을 끝내며 올린다 — 옛 연결에 묶인 요청은 실제 클라이언트처럼 끊김으로 실패한다.
  let connection = 1;
  const call = (method: MethodName) => async (params: unknown) => {
    calls.push({ method, params });
    const fn = impl[method] as ((p: unknown) => unknown) | undefined;
    if (!fn) throw new Error(`fakeCore: 정하지 않은 요청 ${method}`);
    return fn(params);
  };
  const api = {
    workspace: () => workspace,
    scratchpadPath: () => undefined,
    onConnected: (h: (i: ConnectedInfo) => void) => {
      connected.push(h);
      return { dispose: () => connected.splice(connected.indexOf(h), 1) };
    },
    onDisconnected: (h: () => void) => {
      lost.push(h);
      return { dispose: () => lost.splice(lost.indexOf(h), 1) };
    },
    on: (method: string, h: (p: unknown) => void) => {
      handlers.set(method, [...(handlers.get(method) ?? []), h]);
      return { dispose: () => handlers.set(method, (handlers.get(method) ?? []).filter((x) => x !== h)) };
    },
    host: { focus: call('host.focus') },
    released: call('workspace.released'),
    whatsNew: { take: call('whatsNew.take') },
    session: {
      create: call('session.create'), open: call('session.open'), detach: call('session.detach'),
      input: call('session.input'), resize: call('session.resize'), focus: call('session.focus'),
      sendPrompt: call('session.sendPrompt'), closePlan: call('session.closePlan'),
      rename: call('session.rename'), setPinned: call('session.setPinned'), delete: call('session.delete'), list: call('session.list'),
    },
    attachment: { save: call('attachment.save') },
    board: {
      get: call('board.get'), open: call('board.open'), setHidden: call('board.setHidden'),
      renameWorkspace: call('workspace.rename'),
    },
    context: { get: call('context.get'), refine: call('context.refine'), reset: call('context.reset') },
    memory: {
      list: call('memory.list'), read: call('memory.read'), setPinned: call('memory.setPinned'), paths: call('memory.paths'),
    },
    usage: { get: call('usage.get'), refresh: call('usage.refresh') },
    models: { table: call('models.table'), set: call('models.set') },
    settings: { get: call('settings.get'), set: call('settings.set'), migrate: call('settings.migrate'), schema: call('settings.schema') },
    install: { status: call('install.status'), repair: call('install.repair') },
    viewer: { open: call('viewer.open'), close: call('viewer.close'), resolve: call('viewer.resolve') },
    search: { query: call('search.query') },
    monitor: { list: call('monitor.list') },
    currentConnection: () => connection,
    notice: {
      action: async (params: unknown, onConnection: number) => {
        if (onConnection !== connection) throw new CoreRequestError('core 연결이 끊겼다', 'disconnected');
        return call('notice.action')(params);
      },
    },
  } as unknown as CoreApi;
  return {
    api,
    calls,
    emit: (method, params) => (handlers.get(method) ?? []).slice().forEach((h) => h(params)),
    connect: (info) =>
      connected.slice().forEach((h) =>
        h({ hostId: 'h', coreVersion: '0', workspaces: [], reconnect: false, ...info }),
      ),
    disconnect: () => {
      connection += 1;
      lost.slice().forEach((h) => h());
    },
  };
}

/** session.list 한 줄을 짧게 만든다. */
export function listItem(sessionId: string, over: Record<string, unknown> = {}): never {
  return {
    sessionId, model: 'claude', modelSessionId: null, createdAt: '2026-06-25T00:00:00.000Z', closedAt: null,
    running: true, activity: 'idle', cwd: '/repo', viewers: 1, ...over,
  } as never;
}
