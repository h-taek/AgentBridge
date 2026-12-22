// 원격 호스트 페이지(spec/02 6.12절 '설정', 목업 09): 붙인 SSH 호스트의 연결 상태, 연결 끊기 · 다시 연결, 목록에서 빼기. 셋 다 원격 세션을 끝내지 않는다.
import { For, Show } from 'solid-js';
import { connectHost, disconnectHost, forgetHost, hostState, online, savedHosts, type SavedHost } from '../../../core/devices';
import { t } from '../../../i18n';
import { Row, Section } from '../parts';

export function Hosts() {
  const status = (h: SavedHost) =>
    t(online(h.name) ? 'remote.online' : hostState(h.name)?.state === 'connecting' ? 'remote.connecting' : 'remote.offline');
  return (
    <Section title={t('settings.section.hosts')}>
      <For each={savedHosts()}>
        {(h) => (
          <Row id="host" name={h.name} desc={status(h)}>
            <Show
              when={online(h.name)}
              fallback={
                <button type="button" class="btn" onClick={() => void connectHost(h.name)}>
                  {t('remote.reconnect')}
                </button>
              }
            >
              <button type="button" class="btn" onClick={() => void disconnectHost(h.name)}>
                {t('remote.disconnect')}
              </button>
            </Show>
            <button type="button" class="btn" onClick={() => void forgetHost(h.name)}>
              {t('settings.host.forget')}
            </button>
          </Row>
        )}
      </For>
      <Show when={savedHosts().length === 0}>
        <p class="dim pad">{t('settings.host.none')}</p>
      </Show>
    </Section>
  );
}
