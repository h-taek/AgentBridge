// 화면 코드(세션 탭·사이드바·보드·뷰어·알림)가 부르는 core 함수 묶음. 요청·이벤트 이름과 모양은 spec/03 5절이다.
//
// 화면이 지킬 약속 두 가지의 자리가 여기 있다.
//   1. resync 문(spec/03 7.3절): session.resync를 받은 세션의 session.output은 그 세션의 session.open 답을 받을 때까지
//      on('session.output') 처리기에 넘기지 않는다. 문은 답을 받은 순간(그 뒤 줄의 출력보다 먼저) 열린다.
//      session.open·create의 onSnapshot도 그 순간 불리므로, onSnapshot에서 snapshot을 그리면 그 뒤 출력이 순서대로 이어진다.
//      화면은 seq가 snapshot.seq 이하인 출력을 버린다(같은 출력이 snapshot에 이미 들어 있다).
//      open이 시한으로 실패하거나 onSnapshot이 던지면 그 세션의 문은 닫힌 채 둔다(늦은 답은 버린다). 화면이 다시 open하면
//      그 답에서 연다.
//   2. session.openTab(spec/03 5.5·7.3절): 그 세션을 탭으로 열되 초점을 옮기지 않는다(보이는 탭을 바꾸지 않는다).
//      화면은 session.open으로 붙어 snapshot을 받는다.
import type {
  HostWorkspace,
  MethodName,
  RequestParams,
  RequestResult,
  SessionCreateParams,
  SessionCreateResult,
  SessionOpenParams,
  SessionOpenResult,
} from '@ergane/ui/protocol';
import type { ConnectedInfo, ConnectionId, CoreClient, Disposable, EventMethod, EventParams } from './coreClient';

type Call<M extends MethodName> = (params: RequestParams<M>) => Promise<RequestResult<M>>;

interface SnapshotOptions<R> {
  /** 답을 받은 순간 불린다 — 그 뒤에 온 session.output보다 먼저다. */
  onSnapshot?: (result: R) => void;
}

export interface CoreApi {
  /** 이 창의 첫 폴더(host.workspaces.set 답). 폴더가 없거나 아직 붙지 않았으면 undefined. */
  workspace(): HostWorkspace | undefined;
  /** '폴더 없음' 워크스페이스 폴더(core가 hello로 알려 준 값, spec/02 2.9절). 아직 붙지 않았으면 undefined. */
  scratchpadPath(): string | undefined;
  /** 붙을 때마다. 다시 붙었으면(reconnect) 화면은 목록·보드·맥락을 새로 받고 열린 세션 탭을 session.open으로 다시 연다(spec/03 2.3절). */
  onConnected(handler: (info: ConnectedInfo) => void): Disposable;
  /**
   * onConnected로 알린 연결(준비 전에 이벤트를 화면에 넘긴 연결 포함)이 끝날 때 한 번 — 그 연결로 core.closing을 받았거나(내려가는 중) 소켓이 닫혔을 때 먼저 오는 쪽.
   * 같은 연결에 두 번 부르지 않는다. 다시 붙어도 구독은 이어진다.
   */
  onDisconnected(handler: () => void): Disposable;
  /** 지금 이벤트를 주는 연결. 이벤트 처리기 안에서(동기로) 불러 그 이벤트를 낸 연결을 잡는다. 연결이 없으면 null. */
  currentConnection(): ConnectionId | null;
  /** core 이벤트 구독. 다시 붙어도 이어진다. session.output은 resync 문을 거친다. */
  on<M extends EventMethod>(method: M, handler: (params: EventParams<M>) => void): Disposable;

  host: { focus: Call<'host.focus'> };
  /** `workspace.release`에 답한다. */
  released: Call<'workspace.released'>;
  whatsNew: { take: Call<'whatsNew.take'> };
  session: {
    create(params: SessionCreateParams, opts?: SnapshotOptions<SessionCreateResult>): Promise<SessionCreateResult>;
    open(params: SessionOpenParams, opts?: SnapshotOptions<SessionOpenResult>): Promise<SessionOpenResult>;
    detach: Call<'session.detach'>;
    input: Call<'session.input'>;
    resize: Call<'session.resize'>;
    focus: Call<'session.focus'>;
    sendPrompt: Call<'session.sendPrompt'>;
    closePlan: Call<'session.closePlan'>;
    rename: Call<'session.rename'>;
    setPinned: Call<'session.setPinned'>;
    delete: Call<'session.delete'>;
    list: Call<'session.list'>;
  };
  attachment: { save: Call<'attachment.save'> };
  board: {
    get: Call<'board.get'>;
    open: Call<'board.open'>;
    setHidden: Call<'board.setHidden'>;
    renameWorkspace: Call<'workspace.rename'>;
  };
  context: { get: Call<'context.get'>; refine: Call<'context.refine'>; reset: Call<'context.reset'> };
  memory: {
    list: Call<'memory.list'>;
    read: Call<'memory.read'>;
    setPinned: Call<'memory.setPinned'>;
    paths: Call<'memory.paths'>;
  };
  usage: { get: Call<'usage.get'>; refresh: Call<'usage.refresh'> };
  models: { table: Call<'models.table'>; set: Call<'models.set'> };
  settings: {
    get: Call<'settings.get'>;
    set: Call<'settings.set'>;
    migrate: Call<'settings.migrate'>;
    schema: Call<'settings.schema'>;
  };
  install: { status: Call<'install.status'>; repair: Call<'install.repair'> };
  viewer: { open: Call<'viewer.open'>; close: Call<'viewer.close'>; resolve: Call<'viewer.resolve'> };
  search: { query: Call<'search.query'> };
  monitor: { list: Call<'monitor.list'> };
  /** 알림 단추는 알림을 낸 연결(`currentConnection()`)의 core에만 뜻이 있다. 그 연결이 끝났으면 다음 연결로 넘기지 않고 끊김으로 실패한다. */
  notice: { action(params: RequestParams<'notice.action'>, connection: ConnectionId): Promise<RequestResult<'notice.action'>> };
}

export function createCoreApi(client: CoreClient): CoreApi {
  const call = <M extends MethodName>(method: M): Call<M> => (params) => client.request(method, params);

  // resync 문: session.resync를 받은 세션 → 그 세션의 session.open 답까지 출력을 버린다.
  const resyncing = new Set<string>();
  client.on('session.resync', ({ sessionId }) => resyncing.add(sessionId));

  return {
    workspace: () => client.workspaces()[0],
    scratchpadPath: () => client.scratchpadPath(),
    onConnected: (handler) => client.onConnected(handler),
    onDisconnected: (handler) => client.onDisconnected(handler),
    currentConnection: () => client.currentConnection(),
    on(method, handler) {
      if (method !== 'session.output') return client.on(method, handler);
      const h = handler as (p: EventParams<'session.output'>) => void;
      return client.on('session.output', (p) => {
        if (!resyncing.has(p.sessionId)) h(p);
      });
    },

    host: { focus: call('host.focus') },
    released: call('workspace.released'),
    whatsNew: { take: call('whatsNew.take') },
    session: {
      create: (params, opts) =>
        client.request('session.create', params, {
          onReply: (r) => {
            try {
              opts?.onSnapshot?.(r);
            } catch (e) {
              resyncing.add(r.sessionId);
              throw e;
            }
          },
        }),
      open: (params, opts) =>
        client.request('session.open', params, {
          onReply: (r) => {
            try {
              opts?.onSnapshot?.(r);
            } catch (e) {
              resyncing.add(params.sessionId);
              throw e;
            }
            resyncing.delete(params.sessionId);
          },
          // 시한 실패는 그 순간(뒤 줄의 출력보다 먼저) 문을 닫는다.
          onFail: (e) => {
            if (e.kind === 'timeout') resyncing.add(params.sessionId);
          },
        }),
      detach: call('session.detach'),
      input: call('session.input'),
      resize: call('session.resize'),
      focus: call('session.focus'),
      sendPrompt: call('session.sendPrompt'),
      closePlan: call('session.closePlan'),
      rename: call('session.rename'),
      setPinned: call('session.setPinned'),
      delete: call('session.delete'),
      list: call('session.list'),
    },
    attachment: { save: call('attachment.save') },
    board: {
      get: call('board.get'),
      open: call('board.open'),
      setHidden: call('board.setHidden'),
      renameWorkspace: call('workspace.rename'),
    },
    context: { get: call('context.get'), refine: call('context.refine'), reset: call('context.reset') },
    memory: {
      list: call('memory.list'),
      read: call('memory.read'),
      setPinned: call('memory.setPinned'),
      paths: call('memory.paths'),
    },
    usage: { get: call('usage.get'), refresh: call('usage.refresh') },
    models: { table: call('models.table'), set: call('models.set') },
    settings: {
      get: call('settings.get'),
      set: call('settings.set'),
      migrate: call('settings.migrate'),
      schema: call('settings.schema'),
    },
    install: { status: call('install.status'), repair: call('install.repair') },
    viewer: { open: call('viewer.open'), close: call('viewer.close'), resolve: call('viewer.resolve') },
    search: { query: call('search.query') },
    monitor: { list: call('monitor.list') },
    notice: { action: (params, connection) => client.request('notice.action', params, { connection }) },
  };
}
