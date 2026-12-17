// 백엔드 `mobile_*` 명령의 형 있는 감싸기(계획 3.1절)와 화면 스트림 채널. 메시지 규격은 `src-tauri/src/mobile/stream.rs`다.
import { Channel } from '@tauri-apps/api/core';
import { call } from '../../invoke';
import type { DeviceList, DeviceRef } from './model';

export const devices = () => call<DeviceList>('mobile_devices');
export const boot = (device: DeviceRef) => call<void>('mobile_boot', { device });
export const restart = (device: DeviceRef) => call<void>('mobile_restart', { device });
export const home = (device: DeviceRef) => call<void>('mobile_home', { device });
export const power = (device: DeviceRef) => call<void>('mobile_power', { device });

/** 탭마다 아직 끝나지 않은 멈춤. 같은 탭의 새 시작이 늦게 닿은 멈춤에 꺼지지 않게 시작은 이것을 기다린다. */
const stopping = new Map<string, Promise<unknown>>();

export interface StreamHandle {
  stop(): void;
}

/**
 * 탭의 화면 스트림을 시작한다. 메시지는 순서대로 `onMessage`에 온다. 돌려준 `stop`을 부르면 백엔드를 멈추고 그 뒤 메시지는 버린다.
 * 시작 실패(명령 자체의 오류)는 `onFail`로 알린다. 스트림 안의 실패는 상태 메시지(태그 1)로 온다.
 */
export function startStream(tabId: string, device: DeviceRef, onMessage: (data: ArrayBuffer) => void, onFail: (e: unknown) => void): StreamHandle {
  let active = true;
  const channel = new Channel<ArrayBuffer>();
  channel.onmessage = (data) => {
    if (active) onMessage(data);
  };
  (stopping.get(tabId) ?? Promise.resolve())
    .then(() => (active ? call<void>('mobile_stream_start', { tabId, device, channel }) : undefined))
    .catch((e) => {
      if (active) onFail(e);
    });
  return {
    stop() {
      if (!active) return;
      active = false;
      const done = call<void>('mobile_stream_stop', { tabId })
        .catch(() => undefined)
        .finally(() => {
          if (stopping.get(tabId) === done) stopping.delete(tabId);
        });
      stopping.set(tabId, done);
    },
  };
}
