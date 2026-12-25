// 모양 페이지(목업 09 #p-ui): 눈 내리기, 투명 효과와 투명도, 코드 그래프 스타일. 앱 저장소 값이고 바로 반영한다.
// 투명도 막대는 끄는 동안 창에 바로 비추고, 손을 뗄 때 한 번 저장한다(macOS 손쉬운 사용·Liquid Glass 설정처럼 보며 고른다).
import { Show } from 'solid-js';
import { t } from '../../../i18n';
import { toast } from '../../../overlays';
import { Select, Toggle } from '../../../ui/controls';
import { GRAPH_STYLES, type GraphStyle } from '../../graph/style';
import { applyAppearance } from '../appearance';
import { isStoreBlocked } from '../../../app_store/api';
import type { AppSettings } from '../../../app_store/files';
import { app, messageOf, updateApp } from '../data';
import { Row, Section } from '../parts';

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
  const glassOff = () => locked() || !app().appearance.transparency;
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
        <Row id="transparency" name={t('settings.row.transparency')} desc={t('settings.row.transparency.desc')} disabled={locked()}>
          <Toggle
            label={t('settings.row.transparency')}
            checked={app().appearance.transparency}
            disabled={locked()}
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
