// 진단 페이지(목업 09 #p-diag): 실행 중인 앱 · core의 버전과 켜 둔 시간, 로그 폴더, 웹 인스펙터 허용.
import { createResource, Show } from 'solid-js';
import { isStoreBlocked } from '../../../app_store/api';
import { conn } from '../../../core/client';
import { t } from '../../../i18n';
import { toast } from '../../../overlays';
import { Toggle } from '../../../ui/controls';
import { app, messageOf, updateApp } from '../data';
import { appInfo, openLogs, setInspectable } from '../diagnostics';
import { Row, Section } from '../parts';

function uptime(secs: number): string {
  const m = Math.floor(secs / 60);
  const h = Math.floor(m / 60);
  const d = Math.floor(h / 24);
  if (d > 0) return t('settings.uptime.days', { d, h: h % 24 });
  if (h > 0) return t('settings.uptime.hours', { h, m: m % 60 });
  return t('settings.uptime.minutes', { m });
}

export function Diagnostics() {
  const [info] = createResource(() => appInfo().catch(() => undefined));
  const version = () => {
    const i = info();
    if (!i) return '';
    const name = i.commit ? `${i.version} (${i.commit})` : i.version;
    return t('settings.version.value', { app: name, core: conn().coreVersion ?? '-' });
  };
  const copy = () =>
    navigator.clipboard.writeText(version()).then(
      () => void toast({ kind: 'info', message: t('settings.version.copied') }),
      () => undefined,
    );
  const logs = () => openLogs().catch((e: unknown) => void toast({ kind: 'error', message: messageOf(e) }));
  const locked = () => isStoreBlocked('app-settings');
  const allow = async (on: boolean) => {
    try {
      await updateApp((s) => ({ ...s, webInspector: on }));
      await setInspectable(on);
    } catch (e) {
      void toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(e) }) });
    }
  };
  return (
    <>
      <Show when={locked()}>
        <p class="warn banner" data-probe="settings.appStore.blocked">{t('settings.appStore.blocked')}</p>
      </Show>
      <Section title={t('settings.section.running')}>
        <Row id="version" name={t('settings.row.version')} desc={t('settings.row.version.desc')}>
          <span>{version()}</span>
          <button type="button" class="btn" disabled={!info()} onClick={() => void copy()}>
            {t('settings.version.copy')}
          </button>
        </Row>
        <Row id="uptime" name={t('settings.row.uptime')}>
          <span>{info() ? uptime(info()!.uptimeSecs) : ''}</span>
        </Row>
      </Section>
      <Section title={t('settings.section.trouble')}>
        <Row id="logs" name={t('settings.row.logs')} desc={t('settings.row.logs.desc')}>
          <button type="button" class="btn" onClick={() => void logs()}>
            {t('settings.logs.open')}
          </button>
        </Row>
        <Row id="webInspector" name={t('settings.row.webInspector')} desc={t('settings.row.webInspector.desc')} disabled={locked()}>
          <Toggle label={t('settings.row.webInspector')} checked={app().webInspector} disabled={locked()} onChange={(v) => void allow(v)} />
        </Row>
      </Section>
    </>
  );
}
