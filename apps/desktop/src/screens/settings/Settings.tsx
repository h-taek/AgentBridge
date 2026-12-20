// 설정 화면(명세 6.8절, 목업 09). 창 전체를 쓴다. 왼쪽은 '앱으로 돌아가기', 설정 검색, 목차(앱 · AgentBridge · UI), 가운데는 고른 페이지다.
import { For, Show, createSignal, onCleanup, onMount } from 'solid-js';
import { Dynamic } from 'solid-js/web';
import type { Component } from 'solid-js';
import { t } from '../../i18n';
import { Chevron } from '../../ui/chevron';
import { Icon } from '../../ui/icons';
import { goBack } from './back';
import { startSettingsData } from './data';
import { Browser } from './pages/Browser';
import { Agents } from './pages/Agents';
import { Appearance } from './pages/Appearance';
import { Context } from './pages/Context';
import { General } from './pages/General';
import { License } from './pages/License';
import { Models } from './pages/Models';
import { Shortcuts } from './pages/Shortcuts';
import { Usage } from './pages/Usage';
import { matchPages, PAGE_GROUPS, type PageId } from './model';

const BODY: Record<PageId, Component> = {
  browser: Browser,
  general: General,
  shortcuts: Shortcuts,
  agents: Agents,
  models: Models,
  context: Context,
  usage: Usage,
  appearance: Appearance,
  license: License,
};

export function Settings() {
  const [page, setPage] = createSignal<PageId>('general');
  const [query, setQuery] = createSignal('');
  onMount(() => {
    const stop = startSettingsData();
    onCleanup(stop);
  });
  const groups = () =>
    PAGE_GROUPS.map((g) => ({ id: g.id, pages: matchPages(g.pages, query(), t) })).filter((g) => g.pages.length > 0);
  return (
    <div class="settings" data-probe="settings.root">
      <aside class="snav" data-probe="settings.nav">
        <button type="button" class="back" data-probe="settings.back" onClick={goBack}>
          <Chevron dir="left" kind="toggle" />
          {t('settings.back')}
        </button>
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
                      {t(`settings.nav.${id}`)}
                    </button>
                  )}
                </For>
              </>
            )}
          </For>
          <Show when={groups().length === 0}>
            <p class="dim pad">{t('settings.search.empty')}</p>
          </Show>
        </div>
      </aside>
      <main class="sbody">
        <div class="swrap" data-probe={`settings.page.${page()}`}>
          <h1>{t(`settings.nav.${page()}`)}</h1>
          <Dynamic component={BODY[page()]} />
        </div>
      </main>
    </div>
  );
}
