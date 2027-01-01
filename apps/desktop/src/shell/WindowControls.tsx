import { onCleanup, onMount } from 'solid-js';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { hostOs } from '@ergane/ui/platform';
import { call } from '../invoke';
import { t } from '../i18n';
import { closeWindow } from '../state/store';

/** 창마다 지금 보이는 최대화 단추. 단추가 다른 줄로 옮겨 갈 때 앞 단추의 정리가 새 단추의 자리를 지우지 않게 한다. */
const shown = new Map<string | null, HTMLElement>();

/** 최대화 단추의 자리를 알린다. 백엔드가 그 자리에 스냅 배치를 건다. */
function reportSnap(window: string | null, button: HTMLElement): () => void {
  const view = button.ownerDocument.defaultView!;
  const send = () => {
    const r = button.getBoundingClientRect();
    const rect = r.width > 0 ? { x: r.x, y: r.y, width: r.width, height: r.height } : null;
    void call('window_snap_rect', { window, rect }).catch(() => undefined);
  };
  shown.set(window, button);
  const seen = new view.ResizeObserver(send);
  seen.observe(button);
  view.addEventListener('resize', send);
  return () => {
    seen.disconnect();
    view.removeEventListener('resize', send);
    if (shown.get(window) !== button) return;
    shown.delete(window);
    void call('window_snap_rect', { window, rect: null }).catch(() => undefined);
  };
}

export function WindowControls(props: { window?: string }) {
  if (hostOs !== 'windows') return null;
  // 새 창의 화면도 메인 문서에서 만든다. 창 동작은 단추가 놓인 창의 label로 보낸다.
  const label = props.window ? `win-${props.window}` : getCurrentWindow().label;
  const run = (action: 'minimize' | 'toggle_maximize' | 'close') =>
    void invoke(`plugin:window|${action}`, { label }).catch(() => undefined);
  const close = () => props.window ? closeWindow(props.window) : run('close');
  let maximize!: HTMLButtonElement;
  onMount(() => onCleanup(reportSnap(props.window ?? null, maximize)));
  return (
    <div class="win-controls" onPointerDown={(e) => e.stopPropagation()}>
      <button type="button" data-window-control="minimize" title={t('shell.window.minimize')} onClick={() => run('minimize')} />
      <button ref={maximize} type="button" data-window-control="maximize" title={t('shell.window.maximize')} onClick={() => run('toggle_maximize')} />
      <button type="button" data-window-control="close" title={t('shell.window.close')} onClick={close} />
    </div>
  );
}
