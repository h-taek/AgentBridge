// 모양 페이지(목업 09 #p-ui): 눈 내리기와 투명 효과. 앱 저장소 값이고 바로 반영한다.
import { t } from '../../../i18n';
import { toast } from '../../../overlays';
import { Toggle } from '../../../ui/controls';
import { applyTransparency } from '../appearance';
import { app, messageOf, updateApp } from '../data';
import { Row, Section } from '../parts';

export function Appearance() {
  const setAppearance = async (patch: Partial<{ snow: boolean; transparency: boolean }>) => {
    try {
      const next = await updateApp((s) => ({ ...s, appearance: { ...s.appearance, ...patch } }));
      if (patch.transparency !== undefined) applyTransparency(next.appearance.transparency);
    } catch (e) {
      void toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(e) }) });
    }
  };
  return (
    <Section title={t('settings.section.effects')}>
      <Row id="snow" name={t('settings.row.snow')} desc={t('settings.row.snow.desc')}>
        <Toggle label={t('settings.row.snow')} checked={app().appearance.snow} onChange={(v) => void setAppearance({ snow: v })} />
      </Row>
      <Row id="transparency" name={t('settings.row.transparency')} desc={t('settings.row.transparency.desc')}>
        <Toggle
          label={t('settings.row.transparency')}
          checked={app().appearance.transparency}
          onChange={(v) => void setAppearance({ transparency: v })}
        />
      </Row>
    </Section>
  );
}
