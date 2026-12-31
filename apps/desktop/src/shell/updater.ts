// 자동 업데이트 알림(spec/02 6.11절). 백엔드(src-tauri/src/updater)가 새 버전을 내려받아 두면 `updater:ready`를 한 번 보낸다.
// '다시 시작'은 앱을 끌 때와 같은 확인을 거친다(백엔드가 종료 확인 흐름을 태운다). 닫으면 같은 버전은 다시 띄우지 않는다.
import { listen } from '@tauri-apps/api/event';
import { call } from '../invoke';
import { t } from '../i18n';
import { toast } from '../overlays';

const RESTART = 'restart';

/** 공통 틀이 한 번 부른다. */
export function startUpdater(): () => void {
  const off = listen<{ version: string }>('updater:ready', (e) => {
    void toast({
      kind: 'info',
      message: t('shell.updater.ready', [e.payload.version]),
      actions: [{ id: RESTART, label: t('shell.updater.restart') }],
    }).then((id) => {
      if (id === RESTART) void call('updater_restart').catch(() => undefined);
    });
  });
  return () => void off.then((f) => f()).catch(() => undefined);
}
