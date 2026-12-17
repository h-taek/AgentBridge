// 백엔드 `mobile_*` 명령의 형 있는 감싸기(계획 3.1절)와 화면 스트림 채널. 메시지 규격은 `src-tauri/src/mobile/stream.rs`다.
import { Channel } from '@tauri-apps/api/core';
import { documentGeneration } from '../../documentGeneration';
import { call } from '../../invoke';
import type { DeviceList, DeviceRef } from './model';

export const devices = () => call<DeviceList>('mobile_devices');
export const boot = (device: DeviceRef) => call<void>('mobile_boot', { device });
export const restart = (device: DeviceRef) => call<void>('mobile_restart', { device });
export const home = (device: DeviceRef) => call<void>('mobile_home', { device });
export const power = (device: DeviceRef) => call<void>('mobile_power', { device });

/** 탭마다 시작·멈춤을 한 줄로 세운 작업 줄. 멈춤이 아직 끝나지 않은 시작을 앞지르면 닫은 탭의 스트림이 남는다. */
const chains = new Map<string, Promise<unknown>>();

function enqueue<T>(tabId: string, op: () => Promise<T> | T): Promise<T> {
  const next = (chains.get(tabId) ?? Promise.resolve()).catch(() => undefined).then(op);
  chains.set(tabId, next);
  void next
    .catch(() => undefined)
    .finally(() => {
      if (chains.get(tabId) === next) chains.delete(tabId);
    });
  return next;
}

export interface StreamHandle {
  stop(): void;
}

/**
 * 탭의 화면 스트림을 시작한다. 메시지는 순서대로 `onMessage`에 온다. 돌려준 `stop`을 부르면 백엔드를 멈추고 그 뒤 메시지는 버린다.
 * 스트림 번호는 백엔드가 발급해 시작 명령이 돌려준다. 멈춤은 그 번호로 간다(웹뷰가 다시 로드돼도 번호가 겹치지 않는다).
 * 같은 탭의 시작과 멈춤은 서로 끝난 뒤에 간다(앞 일이 끝나기 전에 다음 것을 보내지 않는다).
 * 시작 실패(명령 자체의 오류)는 `onFail`로 알린다. 스트림 안의 실패는 상태 메시지(태그 1)로 온다.
 */
export function startStream(tabId: string, device: DeviceRef, onMessage: (data: ArrayBuffer) => void, onFail: (e: unknown) => void): StreamHandle {
  let active = true;
  let id: number | undefined;
  const channel = new Channel<ArrayBuffer>();
  channel.onmessage = (data) => {
    if (active) onMessage(data);
  };
  enqueue(tabId, async () => {
    if (active) id = await call<number>('mobile_stream_start', { generation: await documentGeneration(), tabId, device, channel });
  }).catch((e) => {
    if (active) onFail(e);
  });
  return {
    stop() {
      if (!active) return;
      active = false;
      void enqueue(tabId, async () => {
        if (id !== undefined) await call<void>('mobile_stream_stop', { tabId, id });
      }).catch(() => undefined);
    },
  };
}
