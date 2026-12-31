// 자동 업데이트 설정(spec/02 6.11절)의 백엔드 호출(src-tauri/src/updater). 백엔드는 화면이 켜라고 할 때까지 스스로 확인하지 않는다.
import { readAppSettings } from '../../app_store/api';
import { call } from '../../invoke';

export const setAutoUpdate = (on: boolean) => call<void>('updater_set_auto', { on });
/** 지금 확인하고 새 버전이 있으면 내려받는다. 재시작을 기다리는 새 버전이 있으면 true, 최신이면 false. */
export const checkUpdate = () => call<boolean>('updater_check');

/** 앱을 켤 때마다 저장된 값을 건다. 설정을 못 읽으면 켠 것으로 본다. */
export function bootUpdates(): void {
  void readAppSettings()
    .then((s) => s.autoUpdate, () => true)
    .then(setAutoUpdate)
    .catch(() => undefined);
}
