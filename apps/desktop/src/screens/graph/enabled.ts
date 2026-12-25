// 기기마다 코드 그래프가 켜져 있는가(core 설정 `codeGraph.enabled`). 꺼져 있으면 왼쪽 메뉴와 명령에서 뺀다(spec/02 6.1절).
import { createSignal } from 'solid-js';
import { on, onReady, request } from '../../core/client';
import { LOCAL, type Device } from '../../core/ref';

const [values, setValues] = createSignal<ReadonlyMap<Device, boolean>>(new Map());

/** 아직 묻지 못한 기기는 꺼진 것으로 본다. 코드 그래프가 없는 옛 core도 그렇다. */
export const graphEnabled = (device: Device): boolean => values().get(device) ?? false;

async function read(device: Device): Promise<void> {
  const r = await request('settings.get', {}, device);
  const on = r.values['codeGraph.enabled'] ?? false;
  setValues((prev) => (prev.get(device) === on ? prev : new Map(prev).set(device, on)));
}

export function startGraphSetting(): () => void {
  const ask = (device: Device = LOCAL) => void read(device).catch(() => undefined);
  const offs = [onReady((r) => ask(r.device)), on('settings.changed', (_p, _epoch, device) => ask(device))];
  return () => offs.forEach((off) => off());
}
