import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { hostOs } from '@ergane/ui/platform';
import { t } from '../i18n';
import { closeWindow } from '../state/store';

export function WindowControls(props: { window?: string }) {
  if (hostOs !== 'windows') return null;
  // 새 창의 화면도 메인 문서에서 만든다. 창 동작은 단추가 놓인 창의 label로 보낸다.
  const label = props.window ? `win-${props.window}` : getCurrentWindow().label;
  const run = (action: 'minimize' | 'toggle_maximize' | 'close') =>
    void invoke(`plugin:window|${action}`, { label }).catch(() => undefined);
  const close = () => props.window ? closeWindow(props.window) : run('close');
  return (
    <div class="win-controls" onPointerDown={(e) => e.stopPropagation()}>
      <button type="button" data-window-control="minimize" title={t('shell.window.minimize')} onClick={() => run('minimize')} />
      <button type="button" data-window-control="maximize" title={t('shell.window.maximize')} onClick={() => run('toggle_maximize')} />
      <button type="button" data-window-control="close" title={t('shell.window.close')} onClick={close} />
    </div>
  );
}
