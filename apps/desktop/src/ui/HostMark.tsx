// 원격 기기 것이라는 표시: 모니터 아이콘 하나(spec/02 6.12절). 끊기면 사선이 그어진 것으로 바뀐다. 마우스를 올리면 호스트 이름을 보인다.
import { Show } from 'solid-js';
import { online } from '../core/devices';
import { deviceOf, LOCAL } from '../core/ref';
import { t } from '../i18n';
import { Icon } from './icons';

/** `at`: 그 기기의 경로나 id. 이 기기 것이면 아무것도 그리지 않는다. */
export function HostMark(props: { at: string; size?: number }) {
  const host = () => deviceOf(props.at);
  return (
    <Show when={host() !== LOCAL}>
      <span class="hostmark" title={online(host()) ? host() : `${host()} · ${t('remote.offline')}`} data-probe="host-mark" data-host={host()}>
        <Icon name={online(host()) ? 'host' : 'host-off'} size={props.size ?? 14} />
      </span>
    </Show>
  );
}
