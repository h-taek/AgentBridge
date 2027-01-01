// 일반 페이지(목업 09 #p-gen): 앱 저장소의 값. 언어는 바로 반영한다. 앱 설정 파일을 옮기지 못했으면 모든 줄을 닫는다.
import { Show, createResource, createSignal } from 'solid-js';
import { hostOs } from '@ergane/ui/platform';
import { conn, request } from '../../../core/client';
import { setLanguage, t } from '../../../i18n';
import { toast } from '../../../overlays';
import { Select, Toggle } from '../../../ui/controls';
import { isStoreBlocked } from '../../../app_store/api';
import { app, messageOf, updateApp } from '../data';
import { shellOptions } from '../model';
import { Row, Section } from '../parts';
import { checkUpdate, setAutoUpdate } from '../updates';
import { save } from './save';

type Lang = 'system' | 'ko' | 'en';

export function General() {
  const langOptions: { value: Lang; label: string }[] = [
    { value: 'system', label: t('settings.language.system') },
    { value: 'ko', label: t('settings.language.ko') },
    { value: 'en', label: t('settings.language.en') },
  ];
  const [available] = createResource(
    () => conn().state === 'ready' && conn().epoch + 1,
    () => request('terminal.shells', {}).then((result) => result.shells, () => undefined),
  );
  const shells = () => shellOptions(app().terminal.shell, available() ?? (hostOs === 'windows' ? [] : undefined));
  const locked = () => isStoreBlocked('app-settings');

  const pickLanguage = (v: Lang) => {
    const language = v === 'system' ? undefined : v;
    setLanguage(language);
    void save((s) => ({ ...s, language }));
  };

  const [checking, setChecking] = createSignal(false);
  const checkNow = async () => {
    setChecking(true);
    try {
      // 새 버전을 내려받았으면 재시작 토스트가 따로 뜬다(shell/updater.ts).
      if (!(await checkUpdate())) void toast({ kind: 'info', message: t('settings.update.latest') });
    } catch (e) {
      void toast({ kind: 'error', message: t('settings.update.failed', { error: messageOf(e) }) });
    } finally {
      setChecking(false);
    }
  };
  const pickAutoUpdate = async (on: boolean) => {
    try {
      await updateApp((s) => ({ ...s, autoUpdate: on }));
      await setAutoUpdate(on);
    } catch (e) {
      void toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(e) }) });
    }
  };

  return (
    <>
      <Show when={locked()}>
        <p class="warn banner" data-probe="settings.appStore.blocked">{t('settings.appStore.blocked')}</p>
      </Show>
      <Section title={t('settings.section.app')}>
        <Row id="language" name={t('settings.row.language')} desc={t('settings.row.language.desc')} disabled={locked()}>
          <Select<Lang> options={langOptions} value={app().language ?? 'system'} onChange={pickLanguage} disabled={locked()} />
        </Row>
        <Row id="restoreWindow" name={t('settings.row.restoreWindow')} desc={t('settings.row.restoreWindow.desc')} disabled={locked()}>
          <Toggle
            label={t('settings.row.restoreWindow')}
            checked={app().restoreWindow}
            disabled={locked()}
            onChange={(v) => void save((s) => ({ ...s, restoreWindow: v }))}
          />
        </Row>
        <Row id="confirmClose" name={t('settings.row.confirmClose')} desc={t('settings.row.confirmClose.desc')} disabled={locked()}>
          <Toggle
            label={t('settings.row.confirmClose')}
            checked={app().confirmClose}
            disabled={locked()}
            onChange={(v) => void save((s) => ({ ...s, confirmClose: v }))}
          />
        </Row>
        <Row id="autoUpdate" name={t('settings.row.autoUpdate')} desc={t('settings.row.autoUpdate.desc')} disabled={locked()}>
          <button type="button" class="btn" disabled={checking()} onClick={() => void checkNow()}>
            {t(checking() ? 'settings.update.checking' : 'settings.update.check')}
          </button>
          <Toggle label={t('settings.row.autoUpdate')} checked={app().autoUpdate} disabled={locked()} onChange={(v) => void pickAutoUpdate(v)} />
        </Row>
      </Section>
      <Section title={t('settings.section.terminal')}>
        <Row id="shell" name={t('settings.row.shell')} desc={t('settings.row.shell.desc')} disabled={locked()}>
          <Select<string>
            options={shells().map((o) => ({ value: o.value, label: o.value === '' ? t('settings.shell.default') : o.label }))}
            value={app().terminal.shell ?? ''}
            disabled={locked()}
            onChange={(v) => {
              void save((s) => ({ ...s, terminal: { ...s.terminal, shell: v === '' ? null : v } }));
            }}
          />
        </Row>
        <Row id="gpu" name={t('settings.row.gpu')} desc={t('settings.row.gpu.desc')} disabled={locked()}>
          <Toggle
            label={t('settings.row.gpu')}
            checked={app().terminal.gpu}
            disabled={locked()}
            onChange={(v) => void save((s) => ({ ...s, terminal: { ...s.terminal, gpu: v } }))}
          />
        </Row>
      </Section>
    </>
  );
}
