import { For, onMount, Show } from 'solid-js';
import { t } from '../../../i18n';
import { toast } from '../../../overlays';
import { messageOf } from '../data';
import { approvedSites, loadApprovedSites, removeApprovedSite } from '../../../tabs/browser/agent/approval';
import { Row, Section } from '../parts';

export function Browser() {
  onMount(() => void loadApprovedSites());
  return <Section title={t('settings.browser.sites')}>
    <p class="dim">{t('settings.browser.description')}</p>
    <Show when={approvedSites().length} fallback={<p class="dim">{t('settings.browser.empty')}</p>}>
      <For each={approvedSites()}>{(origin) => <Row id="approvedSite" name={origin}>
        <button class="btn" onClick={() => void removeApprovedSite(origin).catch((error: unknown) => toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(error) }) }))}>{t('settings.browser.remove')}</button>
      </Row>}</For>
    </Show>
  </Section>;
}
