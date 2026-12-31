// core 연결(계획 3.2절). 기기마다 하나다(이 기기 + 붙인 원격 호스트, spec/03 14.1절). 로직은 link.ts이고, 이 파일은 그것을 백엔드
// `core_link_*` 명령에 붙이고, 요청이 어느 기기 것인지 골라 보내고, 원격에서 온 경로 · id에 기기를 붙인다(ref.ts).
// 요청 시한: 기본 30초, session.open·session.create·context.refine 120초(백엔드가 재고, 붙기를 기다린 시간을 포함한다).
import { errorSentence } from '../i18n';
import { Channel } from '@tauri-apps/api/core';
import type { HostWorkspacesSetResult, RequestParams, RequestResult } from '@ergane/ui/protocol';
import { call } from '../invoke';
import { online } from './devices';
import {
  CoreError,
  createLink,
  type AttachTarget,
  type Backend,
  type ChannelMessage,
  type EventMethod,
  type EventParams,
  type Link,
  type PublicMethod,
  type SessionAttach,
} from './link';
import { LOCAL, unwrapOut, wrapIn, type Device } from './ref';
import { deviceOfSession, noteSession } from './sessionDevice';

function backendOf(device: Device): Backend {
  const to = device === LOCAL ? {} : { device };
  return {
    generation: () => call<number>('core_link_generation', { ...to }),
    subscribe(generation, onMessage) {
      const channel = new Channel<ChannelMessage>();
      channel.onmessage = onMessage;
      return call('core_link_subscribe', { ...to, generation, channel });
    },
    request: (generation, reqId, method, params) => call('core_link_request', { ...to, generation, reqId, method, params }),
    answer: (generation, questionId, accept) => call('core_link_answer', { ...to, generation, questionId, accept }),
    setWorkspaces: (generation, paths, known) =>
      call<HostWorkspacesSetResult>('core_link_set_workspaces', { ...to, generation, paths, known }),
    ack: (generation, sessionId, seq, openGen) => call('core_link_ack', { ...to, generation, sessionId, seq, openGen }),
    noticeAction: (generation, epoch, noticeId, actionId) =>
      call('core_link_notice_action', { ...to, generation, epoch, noticeId, actionId }),
    detachLate: (generation, epoch, sessionId, openGen) =>
      call('core_link_detach_late', { ...to, generation, epoch, sessionId, openGen }),
  };
}

const local = createLink(backendOf(LOCAL));
const links = new Map<Device, Link>([[LOCAL, local]]);
/** 연결이 생길 때마다 거는 일(이벤트 구독). */
const wirings = new Set<{ add(device: Device, link: Link): void }>();

function linkFor(device: Device): Link {
  let link = links.get(device);
  if (!link) {
    links.set(device, (link = createLink(backendOf(device), { now: () => Date.now() }, { remote: true })));
    for (const w of wirings) w.add(device, link);
  }
  return link;
}

/** 붙은 원격 호스트의 core에 붙기 시작한다. */
export const openLink = (device: Device): void => void linkFor(device);
/** 호스트를 목록에서 뺐다. */
export const dropLink = (device: Device): void => void links.delete(device);

const incoming = <T>(device: Device, v: T): T => wrapIn(device, v, '', (id) => noteSession(id, device));

// ─── 요청 · 이벤트 ───

/**
 * 요청을 보낸다. 담긴 경로 · 워크스페이스 · 세션의 기기로 가고, 그런 것이 없으면 `at`이다(없으면 이 기기). 끊긴 기기면 기다리지 않고
 * `unavailable`이다.
 */
export async function request<M extends PublicMethod>(method: M, params: RequestParams<M>, at?: Device): Promise<RequestResult<M>> {
  const { device: named, value } = unwrapOut(params);
  const sessionId = (params as { sessionId?: unknown }).sessionId;
  const device = named ?? at ?? (typeof sessionId === 'string' ? deviceOfSession(sessionId) : LOCAL);
  if (device === LOCAL) return local.request(method, value);
  if (!online(device)) throw new CoreError(errorSentence('unavailable', '원격 연결이 끊겼다', { code: 'remote.disconnected' }), 'unavailable');
  return incoming(device, await linkFor(device).request(method, value));
}

function wire(add: (device: Device, link: Link) => () => void): () => void {
  const offs: (() => void)[] = [];
  const w = { add: (device: Device, link: Link) => void offs.push(add(device, link)) };
  for (const [device, link] of links) w.add(device, link);
  wirings.add(w);
  return () => {
    wirings.delete(w);
    offs.forEach((off) => off());
  };
}

/** core 이벤트. 모든 기기의 것이 온다. 기기를 알 수 있는 칸이 없는 이벤트(사용량 · 설정 등)는 `device`로 가린다. */
export const on = <M extends EventMethod>(method: M, fn: (p: EventParams<M>, epoch: number, device: Device) => void): (() => void) =>
  wire((device, link) => link.on(method, (p, epoch) => fn(incoming(device, p), epoch, device)));

export const onReady = (fn: (r: { epoch: number; reconnected: boolean; device: Device }) => void): (() => void) =>
  wire((device, link) => link.onReady((r) => fn({ ...r, device })));

export const onWorkspaces = (fn: (r: HostWorkspacesSetResult, epoch: number, device: Device) => void): (() => void) =>
  wire((device, link) => link.onWorkspaces((r, epoch) => fn(incoming(device, r), epoch, device)));

/** 그 기기에 이 앱이 연 워크스페이스를 알린다. `known`은 그 가운데 이미 프로젝트로 아는 것의 workspaceId다. */
export async function setWorkspaces(paths: string[], device: Device = LOCAL, known: string[] = []): Promise<HostWorkspacesSetResult> {
  const out = unwrapOut({ paths, workspaceIds: known }).value;
  return incoming(device, await linkFor(device).setWorkspaces(out.paths, out.workspaceIds));
}

export async function attachSession(target: AttachTarget): Promise<SessionAttach> {
  if ('create' in target) {
    const { device = LOCAL, value } = unwrapOut(target.create);
    const a = await linkFor(device).attachSession({ create: value });
    if (device !== LOCAL) noteSession(a.sessionId, device);
    return a;
  }
  return linkFor(deviceOfSession(target.open.sessionId)).attachSession(target);
}

/** 이 기기의 연결 상태. */
export const conn = local.conn;
export const connOf = (device: Device) => linkFor(device).conn();
export const answerReplace = local.answerReplace;
export const noticeAction = (epoch: number, noticeId: string, actionId: string, device: Device = LOCAL): void =>
  linkFor(device).noticeAction(epoch, noticeId, actionId);

export { CoreError } from './link';
export type { AttachTarget, Conn, ConnState, EventMethod, EventParams, PublicMethod, SessionAttach } from './link';
