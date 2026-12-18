// 일반 페이지(목업 09 #p-gen): 앱 저장소의 값. 언어는 바로 반영한다. 앱 설정 파일을 옮기지 못했으면 모든 줄을 닫는다.
import { Show } from 'solid-js';
import { setLanguage, t } from '../../../i18n';
import { toast } from '../../../overlays';
import { Select, Toggle } from '../../../ui/controls';
import { isStoreBlocked } from '../../../app_store/api';
import { app, messageOf, updateApp } from '../data';
import { FONT_SIZE_RANGE, shellOptions } from '../model';
import { Row, Section } from '../parts';
import { RangeInput } from './RangeInput';

type Lang = 'system' | 'ko' | 'en';

async function save(mutate: Parameters<typeof updateApp>[0]): Promise<void> {
  try {
    await updateApp(mutate);
  } catch (e) {
    void toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(e) }) });
  }
}

export function General() {
  const langOptions: { value: Lang; label: string }[] = [
    { value: 'system', label: t('settings.language.system') },
    { value: 'ko', label: t('settings.language.ko') },
    { value: 'en', label: t('settings.language.en') },
  ];
  const shells = () => shellOptions(app().terminal.shell);
  const locked = () => isStoreBlocked('app-settings');

  const pickLanguage = (v: Lang) => {
    const language = v === 'system' ? undefined : v;
    setLanguage(language);
    void save((s) => ({ ...s, language }));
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
        <Row id="fontSize" name={t('settings.row.fontSize')} desc={t('settings.row.fontSize.desc')} disabled={locked()}>
          <RangeInput
            probe="settings.input.fontSize"
            value={app().terminal.fontSize}
            min={FONT_SIZE_RANGE.min}
            max={FONT_SIZE_RANGE.max}
            disabled={locked()}
            onCommit={(n) => void save((s) => ({ ...s, terminal: { ...s.terminal, fontSize: n } }))}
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
