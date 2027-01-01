// 모양 페이지(목업 09 #p-ui): 눈 내리기, 투명 효과와 투명도, 글꼴과 글자 크기 · 줄 높이, 코드 그래프 스타일. 앱 저장소 값이고 바로 반영한다.
// 투명도 막대는 끄는 동안 창에 바로 비추고, 손을 뗄 때 한 번 저장한다(macOS 손쉬운 사용·Liquid Glass 설정처럼 보며 고른다).
import { Show, createSignal } from 'solid-js';
import { hostOs } from '@ergane/ui/platform';
import { t } from '../../../i18n';
import { toast } from '../../../overlays';
import { Select, Toggle } from '../../../ui/controls';
import { GRAPH_STYLES, type GraphStyle } from '../../graph/style';
import { applyAppearance } from '../appearance';
import { isStoreBlocked } from '../../../app_store/api';
import { TERMINAL_LINE_HEIGHTS, TEXT_LINE_HEIGHTS, type AppSettings } from '../../../app_store/files';
import { DEFAULT_MONO } from '../../../ui/fontNames';
import { app, messageOf, updateApp } from '../data';
import { FONT_SIZE_RANGE } from '../model';
import { Row, Section } from '../parts';
import { RangeInput } from './RangeInput';
import { save } from './save';

export function Appearance() {
  const setAppearance = async (patch: Partial<AppSettings['appearance']>) => {
    try {
      const next = await updateApp((s) => ({ ...s, appearance: { ...s.appearance, ...patch } }));
      applyAppearance(next.appearance);
    } catch (e) {
      applyAppearance(app().appearance);
      void toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(e) }) });
    }
  };
  const locked = () => isStoreBlocked('app-settings');
  const transparent = () => hostOs === 'macos' && app().appearance.transparency;
  const effectsOff = () => locked() || hostOs === 'windows';
  const glassOff = () => effectsOff() || !transparent();
  return (
    <>
      <Show when={locked()}>
        <p class="warn banner" data-probe="settings.appStore.blocked">{t('settings.appStore.blocked')}</p>
      </Show>
      <Section title={t('settings.section.effects')}>
        <Row id="snow" name={t('settings.row.snow')} desc={t('settings.row.snow.desc')} disabled={locked()}>
          <Toggle
            label={t('settings.row.snow')}
            checked={app().appearance.snow}
            disabled={locked()}
            onChange={(v) => void setAppearance({ snow: v })}
          />
        </Row>
        <Row id="transparency" name={t('settings.row.transparency')} desc={t('settings.row.transparency.desc')} disabled={effectsOff()}>
          <Toggle
            label={t('settings.row.transparency')}
            checked={transparent()}
            disabled={effectsOff()}
            onChange={(v) => void setAppearance({ transparency: v })}
          />
        </Row>
        <Row id="glass" name={t('settings.row.glass')} desc={t('settings.row.glass.desc')} disabled={glassOff()}>
          <div class="glass-range">
            <span class="gr-end">{t('settings.row.glass.less')}</span>
            <input
              type="range"
              min="0"
              max="100"
              step="1"
              aria-label={t('settings.row.glass')}
              data-probe="settings.glass"
              value={app().appearance.glassLevel}
              disabled={glassOff()}
              onInput={(e) => applyAppearance({ transparency: true, glassLevel: e.currentTarget.valueAsNumber })}
              onChange={(e) => void setAppearance({ glassLevel: e.currentTarget.valueAsNumber })}
            />
            <span class="gr-end">{t('settings.row.glass.more')}</span>
          </div>
        </Row>
      </Section>
      <Section title={t('settings.section.font')}>
        <Row id="font" name={t('settings.row.font')} desc={t('settings.row.font.desc')} disabled={locked()}>
          <TextInput
            probe="settings.input.font"
            value={app().font}
            placeholder={DEFAULT_MONO}
            disabled={locked()}
            onCommit={(v) => void save((s) => ({ ...s, font: v.trim() || DEFAULT_MONO }))}
          />
        </Row>
      </Section>
      <Section title={t('settings.section.terminal')}>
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
      <Section title={t('settings.nav.codeGraph')}>
        <Row id="graphStyle" name={t('settings.row.graphStyle')} desc={t('settings.row.graphStyle.desc')} disabled={locked()}>
          <Select<GraphStyle>
            options={GRAPH_STYLES.map((s) => ({ value: s, label: t(`settings.graphStyle.${s}`) }))}
            value={app().appearance.graphStyle}
            disabled={locked()}
            onChange={(v) => void setAppearance({ graphStyle: v })}
          />
        </Row>
      </Section>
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
