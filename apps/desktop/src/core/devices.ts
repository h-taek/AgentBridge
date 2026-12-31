// 붙인 원격 호스트와 그 연결 상태(spec/02 6.12절). 백엔드 `remote_*`가 붙고 끊기를 맡고, 여기는 그 상태와 `ssh`의 물음을 받아 둔다.
import { Channel } from '@tauri-apps/api/core';
import { createSignal } from 'solid-js';
import { call } from '../invoke';
import { LOCAL, type Device } from './ref';

export interface SavedHost {
  name: string;
  /** '연결 끊기'로 놓았다. */
  paused: boolean;
}

export interface HostState {
  host: Device;
  state: 'connecting' | 'ready' | 'offline';
  reason?: string;
  data?: { detail?: string; version?: string; mine?: string; hostOlder?: boolean; as?: string } | null;
  /** 저절로 다시 붙는 중이다. */
  retrying?: boolean;
  /** 사용자가 누른 연결이다. */
  byUser?: boolean;
  /** ready: 그 기기의 홈 폴더. */
  home?: string;
}

export interface Question {
  id: number;
  host: Device;
  kind: 'secret' | 'host-key';
  prompt: string;
  /** 앞 답이 틀려 다시 묻는다. */
  again: boolean;
}

type Message =
  | { type: 'hosts'; hosts: SavedHost[] }
  | ({ type: 'state' } & HostState)
  | ({ type: 'question' } & Question)
  | { type: 'question-closed'; id: number };

const [savedHosts, setSaved] = createSignal<SavedHost[]>([]);
const [states, setStates] = createSignal<Record<Device, HostState>>({});
const [questions, setQuestions] = createSignal<Question[]>([]);
export { questions, savedHosts };

const stateFns = new Set<(s: HostState, before: HostState | undefined) => void>();

export const hostState = (device: Device): HostState | undefined => states()[device];
/** 그 기기에 지금 요청을 보낼 수 있다. 이 기기는 늘 참이다. */
export const online = (device: Device): boolean => device === LOCAL || states()[device]?.state === 'ready';
/** 붙어 있는 원격 기기. 목록 순서다. */
export const onlineHosts = (): Device[] =>
  savedHosts()
    .map((h) => h.name)
    .filter(online);

export function onHostState(fn: (s: HostState, before: HostState | undefined) => void): () => void {
  stateFns.add(fn);
  return () => void stateFns.delete(fn);
}

/** 원격 기기에 붙을 때마다(처음 · 다시) 부른다. 그 기기에 걸어 둔 감시 · 구독은 끊기며 사라졌으므로 여기서 다시 건다. */
export const onHostReady = (fn: (device: Device) => void): (() => void) =>
  onHostState((s, before) => {
    if (s.state === 'ready' && before?.state !== 'ready') fn(s.host);
  });

function receive(m: Message): void {
  if (m.type === 'hosts') setSaved(m.hosts);
  else if (m.type === 'question') setQuestions((q) => [...q.filter((x) => x.id !== m.id), m]);
  else if (m.type === 'question-closed') setQuestions((q) => q.filter((x) => x.id !== m.id));
  else {
    const before = states()[m.host];
    setStates((s) => ({ ...s, [m.host]: m }));
    for (const fn of [...stateFns]) fn(m, before);
  }
}

export async function startDevices(): Promise<void> {
  const channel = new Channel<Message>();
  channel.onmessage = receive;
  await call('remote_subscribe', { channel });
}

export const configHosts = () => call<string[]>('remote_config_hosts');
export const addConfigHost = (h: { name: string; address: string; port?: number; key?: string }) => call<void>('remote_config_add', h);
export const connectHost = (host: Device) => call<void>('remote_connect', { host });
export const disconnectHost = (host: Device) => call<void>('remote_disconnect', { host });
export const forgetHost = (host: Device) => call<void>('remote_forget', { host });
export const answerQuestion = (id: number, answer: string | null) => call<void>('remote_answer', { id, answer });
