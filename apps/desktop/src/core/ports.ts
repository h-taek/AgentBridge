// 원격 기기의 localhost를 이 기기의 브라우저 탭에서 열기(spec/02 6.12절). 포트마다 SSH 연결에 얹어 잇는다. 이 기기가 이미 쓰는 포트면 빈 포트로
// 이으므로, 탭이 여는 주소(이 기기의 포트)와 탭에 적어 두는 주소(원격의 포트)를 서로 바꾼다.
import { createSignal } from 'solid-js';
import { call } from '../invoke';
import { onHostReady } from './devices';
import { LOCAL, type Device } from './ref';

const LOOPBACK: ReadonlySet<string> = new Set(['localhost', '127.0.0.1', '[::1]']);

/** 기기마다 원격 포트 → 이 기기의 포트. */
const [ports, setPorts] = createSignal<Record<Device, Record<number, number>>>({});

function parse(url: string): URL | null {
  try {
    const u = new URL(url);
    return /^https?:$/.test(u.protocol) && LOOPBACK.has(u.hostname) ? u : null;
  } catch {
    return null;
  }
}

const portOf = (u: URL): number => Number(u.port || (u.protocol === 'https:' ? 443 : 80));
const withPort = (u: URL, port: number): string => {
  if (portOf(u) === port) return u.href;
  const next = new URL(u.href);
  next.port = String(port);
  return next.href;
};

/** 이 주소를 열려면 먼저 이어야 하는 원격 포트. 이미 이었거나 원격의 것이 아니면 null. */
export function missingPort(device: Device, url: string): number | null {
  const u = device === LOCAL ? null : parse(url);
  return u && !(portOf(u) in (ports()[device] ?? {})) ? portOf(u) : null;
}

export async function openPort(device: Device, port: number, prefer?: number): Promise<void> {
  const local = await call<number>('remote_port', { host: device, port, prefer });
  setPorts((all) => ({ ...all, [device]: { ...all[device], [port]: local } }));
}

/** 탭이 원격의 localhost로 갔다: 그 사이 원격에 새로 뜬 다른 포트도 이어 둔다. `url`은 이 기기의 탭이 연 주소다. */
export function refreshPorts(device: Device, url: string): void {
  const u = device === LOCAL ? null : parse(toRemote(device, url));
  if (u && portOf(u) in (ports()[device] ?? {})) void openPort(device, portOf(u)).catch(() => undefined);
}

/** 기기마다 localhost를 쓰는 탭 수. */
const holders = new Map<Device, number>();

/** 탭이 그 기기의 localhost를 쓰기 시작했다. 돌려받은 함수를 탭이 닫힐 때 부르고, 마지막 탭이면 이은 포트를 모두 거둔다. */
export function holdPorts(device: Device): () => void {
  holders.set(device, (holders.get(device) ?? 0) + 1);
  return () => {
    const left = holders.get(device)! - 1;
    holders.set(device, left);
    if (left > 0) return;
    setPorts((all) => ({ ...all, [device]: {} }));
    void call('remote_ports_close', { host: device }).catch(() => undefined);
  };
}

export const isLoopback = (url: string): boolean => parse(url) !== null;

/** 원격에서 본 주소 → 이 기기의 탭이 여는 주소. 이은 포트만 바꾼다. */
export function toLocal(device: Device, url: string): string {
  const u = device === LOCAL ? null : parse(url);
  const local = u && ports()[device]?.[portOf(u)];
  return u && local ? withPort(u, local) : url;
}

/** 이 기기의 탭이 연 주소 → 원격에서 본 주소. */
export function toRemote(device: Device, url: string): string {
  const u = device === LOCAL ? null : parse(url);
  const hit = u && Object.entries(ports()[device] ?? {}).find(([, local]) => local === portOf(u));
  return u && hit ? withPort(u, Number(hit[0])) : url;
}

/** 필요하면 잇고 여는 주소를 준다. */
export async function reach(device: Device, url: string): Promise<string> {
  const port = missingPort(device, url);
  if (port !== null) await openPort(device, port);
  return toLocal(device, url);
}

// 끊기면 이은 것이 사라진다. 다시 붙으면 쓰던 포트로 다시 잇는다.
onHostReady((device) => {
  for (const [port, local] of Object.entries(ports()[device] ?? {})) void openPort(device, Number(port), local).catch(() => undefined);
});
