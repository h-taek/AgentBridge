// 에이전트 페이지(목업 09 #p-har): 하니스마다 실행 파일, 로그인, 훅, 스킬, 실행 인자.
// 훅 다시 설치는 core의 설치 요청이다. 실행 인자는 core 설정이라 깨진 파일이면 막는다.
import { For, Show } from 'solid-js';
import type { Harness, SettingsPatch } from '@agentbridge/ui/protocol';
import { t } from '../../../i18n';
import { toast } from '../../../overlays';
import { addToken, HARNESSES, HARNESS_NAME, isWholeFileBroken, skillSummary } from '../model';
import { Row, Section } from '../parts';
import { coreValues, coreErrors, harnessInfo, install, messageOf, repairHook, saveCore } from '../data';

function ArgInput(props: { harness: Harness; disabled: boolean }) {
  const key = () => `launchArgs.${props.harness}` as const;
  const args = () => (coreValues()?.[key()] ?? []) as string[];
  const save = async (next: string[]) => {
    try {
      await saveCore({ [key()]: next } as SettingsPatch);
    } catch (e) {
      void toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(e) }) });
    }
  };
  return (
    <div class="argin" classList={{ off: props.disabled }} data-probe={`settings.args.${props.harness}`}>
      <For each={args()}>
        {(a, i) => (
          <span class="tok">
            {a}
            <button
              type="button"
              class="tx"
              title={t('settings.launchArgs.remove')}
              disabled={props.disabled}
              onClick={() => void save(args().filter((_, j) => j !== i()))}
            >
              ×
            </button>
          </span>
        )}
      </For>
      <input
        placeholder={t('settings.launchArgs.placeholder')}
        disabled={props.disabled}
        onKeyDown={(e) => {
          if (e.key !== 'Enter') return;
          const next = addToken(args(), e.currentTarget.value);
          e.currentTarget.value = '';
          if (next.length !== args().length) void save(next);
        }}
      />
    </div>
  );
}

function HarnessBlock(props: { harness: Harness }) {
  const info = () => harnessInfo().find((x) => x.harness === props.harness);
  const hook = () => install()?.hooks.find((x) => x.harness === props.harness);
  const issues = () => (install()?.issues ?? []).filter((x) => x.harness === props.harness);
  const skills = () => skillSummary(install()?.skills ?? [], props.harness);
  const broken = () => isWholeFileBroken(coreErrors());
  const version = () => info()?.version ?? '';
  const path = () => info()?.path ?? t('settings.binary.missing');
  const skillText = () => {
    const s = skills();
    if (s.total === 0) return t('settings.skills.missing');
    if (s.installed === s.total) return t('settings.skills.installed', { n: s.total });
    if (s.installed === 0) return t('settings.skills.missing');
    return t('settings.skills.partial', { n: s.installed, total: s.total });
  };
  return (
    <Section title={HARNESS_NAME[props.harness]}>
      <Row id={`binary.${props.harness}`} name={t('settings.row.binary')} desc={t('settings.row.binary.desc')}>
        <span class="v">{version() ? `${path()} · ${version()}` : path()}</span>
      </Row>
      <Row id={`login.${props.harness}`} name={t('settings.row.login')} desc={t('settings.row.login.desc')}>
        <span class="v">{info()?.loggedIn ? t('settings.login.yes') : t('settings.login.no')}</span>
      </Row>
      <Row
        id={`hooks.${props.harness}`}
        name={t('settings.row.hooks')}
        desc={t('settings.row.hooks.desc')}
        warn={issues().map((i) => i.reason).join(' · ') || undefined}
      >
        <span class="v">{hook()?.installed ? t('settings.hooks.installed') : t('settings.hooks.missing')}</span>
        <Show when={hook() && !hook()!.installed}>
          <button type="button" class="btn" onClick={() => void repairHook(props.harness).catch((e) => toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(e) }) }))}>
            {t('settings.hooks.repair')}
          </button>
        </Show>
      </Row>
      <Row id={`skills.${props.harness}`} name={t('settings.row.skills')} desc={t('settings.row.skills.desc')}>
        <span class="v">{skillText()}</span>
      </Row>
      <Row id={`launchArgs.${props.harness}`} name={t('settings.row.launchArgs')} desc={t('settings.row.launchArgs.desc')} disabled={broken()}>
        <ArgInput harness={props.harness} disabled={broken()} />
      </Row>
    </Section>
  );
}

export function Agents() {
  return <For each={HARNESSES}>{(h) => <HarnessBlock harness={h} />}</For>;
}
