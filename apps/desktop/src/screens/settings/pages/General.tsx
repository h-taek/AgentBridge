// 일반 페이지(목업 09 #p-gen): 앱 저장소의 값. 언어는 바로 반영한다. 앱 설정 파일을 옮기지 못했으면 모든 줄을 닫는다.
import { Show, createSignal } from 'solid-js';
import { setLanguage, t } from '../../../i18n';
import { toast } from '../../../overlays';
import { Select, Toggle } from '../../../ui/controls';
import { isStoreBlocked } from '../../../app_store/api';
import { TERMINAL_LINE_HEIGHTS, TEXT_LINE_HEIGHTS, type AppSettings } from '../../../app_store/files';
import { SF_MONO } from '../../../ui/monoFont';
import { app, messageOf, updateApp } from '../data';
import { FONT_SIZE_RANGE, shellOptions } from '../model';
import { Row, Section } from '../parts';
import { checkUpdate, setAutoUpdate } from '../updates';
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

  const [checking, setChecking] = createSignal(false);
  const checkNow = async () => {
    setChecking(true);
    try {
      // 새 버전을 설치했으면 재시작 토스트가 따로 뜬다(shell/updater.ts).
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
      <Section title={t('settings.section.font')}>
        <Row id="font" name={t('settings.row.font')} desc={t('settings.row.font.desc')} disabled={locked()}>
          <TextInput
            probe="settings.input.font"
            value={app().font}
            placeholder={SF_MONO}
            disabled={locked()}
            onCommit={(v) => void save((s) => ({ ...s, font: v.trim() === '' ? SF_MONO : v.trim() }))}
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
        <Row id="lineHeight" name={t('settings.row.lineHeight')} desc={t('settings.row.lineHeight.desc')} disabled={locked()}>
          <Select<string>
            options={TERMINAL_LINE_HEIGHTS.map((v) => ({ value: String(v), label: v.toFixed(1) }))}
            value={String(app().terminal.lineHeight)}
            disabled={locked()}
            onChange={(v) => void save((s) => ({ ...s, terminal: { ...s.terminal, lineHeight: Number(v) } }))}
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
      <TextSection
        area="editor"
        title={t('settings.section.editor')}
        fontDesc={t('settings.row.editorFontSize.desc')}
        lineDesc={t('settings.row.editorLineHeight.desc')}
      />
      <TextSection
        area="preview"
        title={t('settings.section.preview')}
        fontDesc={t('settings.row.previewFontSize.desc')}
        lineDesc={t('settings.row.previewLineHeight.desc')}
      />
    </>
  );
}

/** 편집기(편집기·diff 탭)와 md 미리보기의 글자 크기·줄 높이. 저장하면 바로 반영된다(settings/appearance.ts의 CSS 변수). */
function TextSection(props: { area: 'editor' | 'preview'; title: string; fontDesc: string; lineDesc: string }) {
  const locked = () => isStoreBlocked('app-settings');
  const cur = () => app()[props.area];
  const set = (patch: Partial<AppSettings['editor']>) => void save((s) => ({ ...s, [props.area]: { ...s[props.area], ...patch } }));
  return (
    <Section title={props.title}>
      <Row id={`${props.area}FontSize`} name={t('settings.row.fontSize')} desc={props.fontDesc} disabled={locked()}>
        <RangeInput
          probe={`settings.input.${props.area}FontSize`}
          value={cur().fontSize}
          min={FONT_SIZE_RANGE.min}
          max={FONT_SIZE_RANGE.max}
          disabled={locked()}
          onCommit={(n) => set({ fontSize: n })}
        />
      </Row>
      <Row id={`${props.area}LineHeight`} name={t('settings.row.lineHeight')} desc={props.lineDesc} disabled={locked()}>
        <Select<string>
          options={TEXT_LINE_HEIGHTS.map((v) => ({ value: String(v), label: v.toFixed(1) }))}
          value={String(cur().lineHeight)}
          disabled={locked()}
          onChange={(v) => set({ lineHeight: Number(v) })}
        />
      </Row>
    </Section>
  );
}

/** 글자 입력 칸. Enter를 치거나 칸을 떠날 때 확정하고, Esc는 되돌린다. */
function TextInput(props: { probe: string; value: string; placeholder?: string; disabled?: boolean; onCommit: (v: string) => void }) {
  const [draft, setDraft] = createSignal<string | null>(null);
  const commit = () => {
    const d = draft();
    setDraft(null);
    if (d !== null && d !== props.value) props.onCommit(d);
  };
  return (
    <span class="num-wrap">
      <input
        class="num text"
        type="text"
        data-probe={props.probe}
        value={draft() ?? props.value}
        placeholder={props.placeholder}
        disabled={props.disabled}
        spellcheck={false}
        autocapitalize="off"
        onInput={(e) => setDraft(e.currentTarget.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === 'Enter') e.currentTarget.blur();
          if (e.key === 'Escape') setDraft(null);
        }}
      />
    </span>
  );
}
