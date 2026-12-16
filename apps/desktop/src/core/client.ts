// core 연결(계획 3.2절). 앱 하나에 하나다. 로직은 link.ts이고, 이 파일은 그것을 백엔드 `core_link_*` 명령에 붙인다.
// 요청 시한: 기본 30초, session.open·session.create·context.refine 120초(백엔드가 재고, 붙기를 기다린 시간을 포함한다).
import { Channel } from '@tauri-apps/api/core';
import type { HostWorkspacesSetResult } from '@agentbridge/ui/protocol';
import { call } from '../invoke';
import { createLink, type ChannelMessage } from './link';

const link = createLink({
  generation: () => call<number>('core_link_generation'),
  subscribe(generation, onMessage) {
    const channel = new Channel<ChannelMessage>();
    channel.onmessage = onMessage;
    return call('core_link_subscribe', { generation, channel });
  },
  request: (generation, reqId, method, params) => call('core_link_request', { generation, reqId, method, params }),
  answer: (generation, questionId, accept) => call('core_link_answer', { generation, questionId, accept }),
  setWorkspaces: (generation, paths) =>
    call<HostWorkspacesSetResult>('core_link_set_workspaces', { generation, paths }),
  ack: (generation, sessionId, seq, openGen) => call('core_link_ack', { generation, sessionId, seq, openGen }),
  noticeAction: (generation, epoch, noticeId, actionId) =>
    call('core_link_notice_action', { generation, epoch, noticeId, actionId }),
  detachLate: (generation, epoch, sessionId, openGen) =>
    call('core_link_detach_late', { generation, epoch, sessionId, openGen }),
});

export const { conn, request, on, onReady, onWorkspaces, setWorkspaces, answerReplace, noticeAction, attachSession } = link;
export { CoreError } from './link';
export type { AttachTarget, Conn, ConnState, EventMethod, EventParams, PublicMethod, SessionAttach } from './link';
