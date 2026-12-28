// 기기마다 켜고 끄는 core 기능(spec/02 7절). 코드 그래프는 꺼져 있으면 왼쪽 메뉴와 명령에서 빼고(6.1절), 코디네이터는 세션의 고정 메뉴를
// 뺀다(2.2절).
import { createSignal } from 'solid-js';
import type { SettingsValues } from '@ergane/ui/protocol';
import { on, onReady, request } from './client';
import { LOCAL, type Device } from './ref';

type Switch = 'codeGraph.enabled' | 'experimental.coordinator';

const [values, setValues] = createSignal<ReadonlyMap<Device, SettingsValues>>(new Map());

/** 아직 묻지 못한 기기는 꺼진 것으로 본다. 그 기능이 없는 옛 core도 그렇다. */
const enabled = (key: Switch, device: Device): boolean => values().get(device)?.[key] ?? false;

export const graphEnabled = (device: Device): boolean => enabled('codeGraph.enabled', device);
export const coordinatorEnabled = (device: Device): boolean => enabled('experimental.coordinator', device);

async function read(device: Device): Promise<void> {
  const r = await request('settings.get', {}, device);
  setValues((prev) => new Map(prev).set(device, r.values));
}

export function startCoreSwitches(): () => void {
  const ask = (device: Device = LOCAL) => void read(device).catch(() => undefined);
  const offs = [onReady((r) => ask(r.device)), on('settings.changed', (_p, _epoch, device) => ask(device))];
  return () => offs.forEach((off) => off());
}
