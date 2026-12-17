// 일반 페이지(목업 09 #p-gen): 앱 저장소의 값. 언어는 바로 반영한다.
import { setLanguage, t } from '../../../i18n';
import { toast } from '../../../overlays';
import { Select, Toggle } from '../../../ui/controls';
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

  const pickLanguage = (v: Lang) => {
    const language = v === 'system' ? undefined : v;
    setLanguage(language);
    void save((s) => ({ ...s, language }));
  };

  return (
    <>
      <Section title={t('settings.section.app')}>
        <Row id="language" name={t('settings.row.language')} desc={t('settings.row.language.desc')}>
          <Select<Lang> options={langOptions} value={app().language ?? 'system'} onChange={pickLanguage} />
        </Row>
        <Row id="restoreWindow" name={t('settings.row.restoreWindow')} desc={t('settings.row.restoreWindow.desc')}>
          <Toggle
            label={t('settings.row.restoreWindow')}
            checked={app().restoreWindow}
            onChange={(v) => void save((s) => ({ ...s, restoreWindow: v }))}
          />
        </Row>
        <Row id="confirmClose" name={t('settings.row.confirmClose')} desc={t('settings.row.confirmClose.desc')}>
          <Toggle
            label={t('settings.row.confirmClose')}
            checked={app().confirmClose}
            onChange={(v) => void save((s) => ({ ...s, confirmClose: v }))}
          />
        </Row>
      </Section>
      <Section title={t('settings.section.terminal')}>
        <Row id="shell" name={t('settings.row.shell')} desc={t('settings.row.shell.desc')}>
          <Select<string>
            options={shells().map((o) => ({ value: o.value, label: o.value === '' ? t('settings.shell.default') : o.label }))}
            value={app().terminal.shell ?? ''}
            onChange={(v) => {
              void save((s) => ({ ...s, terminal: { ...s.terminal, shell: v === '' ? null : v } }));
            }}
          />
        </Row>
        <Row id="fontSize" name={t('settings.row.fontSize')} desc={t('settings.row.fontSize.desc')}>
          <RangeInput
            probe="settings.input.fontSize"
            value={app().terminal.fontSize}
            min={FONT_SIZE_RANGE.min}
            max={FONT_SIZE_RANGE.max}
            onCommit={(n) => void save((s) => ({ ...s, terminal: { ...s.terminal, fontSize: n } }))}
          />
        </Row>
      </Section>
    </>
  );
}
