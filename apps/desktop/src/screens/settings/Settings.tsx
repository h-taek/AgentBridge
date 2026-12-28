// 설정 화면(명세 6.8절, 목업 09). 창 전체를 쓴다. 왼쪽은 '앱으로 돌아가기', 설정 검색, 목차(앱 · Ergane · UI), 가운데는 고른 페이지다.
import { For, Show, createEffect, createSignal, on, onCleanup, untrack } from 'solid-js';
import { Dynamic } from 'solid-js/web';
import type { Component } from 'solid-js';
import { t } from '../../i18n';
import { Chevron } from '../../ui/chevron';
import { Icon } from '../../ui/icons';
import { goBack } from './back';
import { connectHost, online, savedHosts } from '../../core/devices';
import { deviceOf, LOCAL, type Device } from '../../core/ref';
import { state } from '../../state/store';
import { device, setDevice, startSettingsData } from './data';
import { Hosts } from './pages/Hosts';
import { Row } from './parts';
import { Agents } from './pages/Agents';
import { Appearance } from './pages/Appearance';
import { CodeGraph } from './pages/CodeGraph';
import { Context } from './pages/Context';
import { Experimental } from './pages/Experimental';
import { General } from './pages/General';
import { License } from './pages/License';
import { Diagnostics } from './pages/Diagnostics';
import { Models } from './pages/Models';
import { Shortcuts } from './pages/Shortcuts';
import { Usage } from './pages/Usage';
import { HOST_PAGES, matchPages, PAGE_GROUPS, type PageId } from './model';

const BODY: Record<PageId, Component> = {
  general: General,
  shortcuts: Shortcuts,
  agents: Agents,
  models: Models,
  context: Context,
  codeGraph: CodeGraph,
  usage: Usage,
  experimental: Experimental,
  appearance: Appearance,
  license: License,
  hosts: Hosts,
  diagnostics: Diagnostics,
};

const ICON: Record<PageId, string> = {
  general: 'gear',
  appearance: 'palette',
  hosts: 'host',
  diagnostics: 'pulse',
  shortcuts: 'keyboard',
  license: 'copyright',
  agents: 'term',
  models: 'chart',
  context: 'book',
  codeGraph: 'graph',
  usage: 'gauge',
  experimental: 'flask',
};

export function Settings() {
  // 초점 프로젝트의 기기 탭이 골라져 있다.
  const first = untrack(() => deviceOf(state.focusPath));
  setDevice(savedHosts().some((h) => h.name === first) ? first : LOCAL);
  const [page, setPage] = createSignal<PageId>(untrack(device) === LOCAL ? 'general' : 'agents');
  const pick = (to: Device) => {
    if (to !== LOCAL && !HOST_PAGES.includes(page())) setPage('agents');
    setDevice(to);
  };
  // 고른 호스트를 목록에서 뺐다.
  createEffect(() => {
    if (device() !== LOCAL && !savedHosts().some((h) => h.name === device())) pick(LOCAL);
  });
  const [query, setQuery] = createSignal('');
  createEffect(on(device, () => onCleanup(startSettingsData())));
  const groups = () =>
    (online(device()) ? PAGE_GROUPS : [])
      .map((g) => ({ id: g.id, pages: device() === LOCAL ? g.pages : g.pages.filter((p) => HOST_PAGES.includes(p)) }))
      .map((g) => ({ id: g.id, pages: matchPages(g.pages, query(), t) }))
      .filter((g) => g.pages.length > 0);
  return (
    <div class="settings" data-probe="settings.root">
      <aside class="snav" data-probe="settings.nav">
        <button type="button" class="back" data-probe="settings.back" onClick={goBack}>
          <Chevron dir="left" kind="toggle" />
          {t('settings.back')}
        </button>
        <Show when={savedHosts().length > 0}>
          <div class="devtabs" role="tablist" data-probe="settings.devices">
            <For each={[LOCAL, ...savedHosts().map((h) => h.name)]}>
              {(d) => (
                <button type="button" role="tab" aria-selected={device() === d} classList={{ on: device() === d }} onClick={() => pick(d)}>
                  {d === LOCAL ? t('settings.device.user') : d}
                </button>
              )}
            </For>
          </div>
        </Show>
        <label class="sfind">
          <Icon name="search" size={14} />
          <input
            type="search"
            data-probe="settings.search"
            placeholder={t('settings.search.placeholder')}
            value={query()}
            onInput={(e) => setQuery(e.currentTarget.value)}
          />
        </label>
        <div class="nlist">
          <For each={groups()}>
            {(g) => (
              <>
                <div class="ng">{t(`settings.group.${g.id}`)}</div>
                <For each={g.pages}>
                  {(id) => (
                    <button
                      type="button"
                      class="ni"
                      classList={{ on: page() === id }}
                      data-probe={`settings.nav.${id}`}
                      onClick={() => setPage(id)}
                    >
                      <Icon name={ICON[id]} />
                      {t(`settings.nav.${id}`)}
                    </button>
                  )}
                </For>
              </>
            )}
          </For>
          <Show when={groups().length === 0 && online(device())}>
            <p class="dim pad">{t('settings.search.empty')}</p>
          </Show>
        </div>
      </aside>
      <main class="sbody">
        <Show when={online(device())} fallback={<Offline host={device()} />}>
          <div class="swrap" data-probe={`settings.page.${page()}`}>
            <h1>{t(`settings.nav.${page()}`)}</h1>
            <Dynamic component={BODY[page()]} />
          </div>
        </Show>
      </main>
    </div>
  );
}

/** 끊긴 호스트의 탭. */
function Offline(props: { host: Device }) {
  return (
    <div class="swrap" data-probe="settings.page.offline">
      <h1>{props.host}</h1>
      <section class="ssec">
        <Row id="offline" name={t('remote.offline')}>
          <button type="button" class="btn" onClick={() => void connectHost(props.host)}>
            {t('remote.reconnect')}
          </button>
        </Row>
      </section>
    </div>
  );
}
