// 코드 그래프 페이지(spec/02 6.8절): core 설정. 끄면 그 기기의 색인이 멈추고 왼쪽 메뉴와 에이전트 명령에서 빠진다.
import { Show } from 'solid-js';
import { t } from '../../../i18n';
import { Toggle } from '../../../ui/controls';
import { coreErrors, coreFailure, coreValues } from '../data';
import { isWholeFileBroken } from '../model';
import { Row, Section } from '../parts';
import { save } from './Context';

export function CodeGraph() {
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
      <Section title={t('settings.section.codeGraph')}>
        <Row
          id="codeGraph"
          name={t('settings.row.codeGraph')}
          desc={t('settings.row.codeGraph.desc')}
          warn={coreErrors().find((e) => e.key === 'codeGraph.enabled')?.message}
          disabled={broken()}
        >
          <Toggle
            label={t('settings.row.codeGraph')}
            checked={coreValues()!['codeGraph.enabled'] ?? true}
            disabled={broken()}
            onChange={(v) => void save({ 'codeGraph.enabled': v })}
          />
        </Row>
      </Section>
    </Show>
  );
}
