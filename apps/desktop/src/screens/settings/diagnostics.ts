// 진단 페이지의 백엔드 호출(src-tauri/src/diag.rs). 웹 인스펙터 허용은 앱을 켤 때마다 저장된 값으로 다시 건다.
import { readAppSettings } from '../../app_store/api';
import { call } from '../../invoke';

export interface AppInfo {
  version: string;
  /** 빌드한 커밋. 모르면 빈 글자다. */
  commit: string;
  uptimeSecs: number;
}

export const appInfo = () => call<AppInfo>('diag_info');
export const openLogs = () => call<void>('diag_open_logs');
export const setInspectable = (on: boolean) => call<void>('diag_set_inspectable', { on });

/** 꺼져 있으면 부르지 않는다: 개발 빌드는 늘 인스펙터가 붙는다. */
export function bootDiagnostics(): void {
  void readAppSettings()
    .then((s) => (s.webInspector ? setInspectable(true) : undefined))
    .catch(() => undefined);
}
