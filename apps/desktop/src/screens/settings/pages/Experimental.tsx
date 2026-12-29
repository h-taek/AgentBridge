// 실험 페이지(spec/02 6.8절): core 설정. 기본으로 끄고 내보내는 기능을 켠다.
import { Show } from 'solid-js';
import { t } from '../../../i18n';
import { Toggle } from '../../../ui/controls';
import { coreErrors, coreFailure, coreValues } from '../data';
import { isWholeFileBroken } from '../model';
import { Row, Section } from '../parts';
import { save } from './Context';

export function Experimental() {
  const broken = () => isWholeFileBroken(coreErrors());
  return (
    <Show
      when={coreValues()}
      fallback={
        <Show when={coreFailure()} fallback={<p class="dim">{t('settings.core.waiting')}</p>}>
          <p class="warn">{t('settings.core.error', { error: coreFailure()! })}</p>
        </Show>
      }
    >
      <Show when={broken()}>
        <p class="warn banner">{t('settings.broken')}</p>
      </Show>
      <Section title={t('settings.section.experimental')}>
        <Row
          id="coordinator"
          name={t('settings.row.coordinator')}
          desc={t('settings.row.coordinator.desc')}
          warn={coreErrors().find((e) => e.key === 'experimental.coordinator')?.message}
          disabled={broken()}
        >
          <Toggle
            label={t('settings.row.coordinator')}
            checked={coreValues()!['experimental.coordinator'] ?? false}
            disabled={broken()}
            onChange={(v) => void save({ 'experimental.coordinator': v })}
          />
        </Row>
      </Section>
    </Show>
  );
}
