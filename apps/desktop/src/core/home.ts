// 기기마다의 홈 폴더. 경로를 `~`로 줄이고 `~/…`로 친 주소를 푸는 데 쓴다. 원격 것은 붙을 때 받는다.
import { homeDir } from '@tauri-apps/api/path';
import { createSignal } from 'solid-js';
import { hostState } from './devices';
import { readRef, LOCAL, type Device } from './ref';

const [local, setLocal] = createSignal<string | null>(null);
let asked = false;

/** 그 기기의 홈(기기를 붙이지 않은 경로). 아직 모르면 null. */
export function homeOf(device: Device): string | null {
  if (device !== LOCAL) return hostState(device)?.home ?? null;
  if (!asked) {
    asked = true;
    homeDir().then((home) => setLocal(readRef(home)), () => undefined);
  }
  return local();
}
