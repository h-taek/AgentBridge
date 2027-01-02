// 에이전트 페이지(목업 09 #p-har): 하니스마다 실행 파일, 로그인, 훅, 스킬, 실행 인자.
// 훅 다시 설치는 core의 설치 요청이다. 실행 인자는 core 설정이라 깨진 파일이면 막는다.
import { displayPath } from '../../../core/ref';
import { For, Show } from 'solid-js';
import type { Harness } from '@ergane/ui/protocol';
import { t } from '../../../i18n';
import { toast } from '../../../overlays';
import { addToken, HARNESSES, harnessName, isWholeFileBroken, removeAt, skillSummary } from '../model';
import { Row, Section } from '../parts';
import { coreErrors, coreFailure, coreReady, coreValues, editLaunchArgs, harnessInfo, install, messageOf, repairHook } from '../data';

/** 실행 인자 칩 입력. core 설정을 읽은 뒤에만 열리고, 깨진 파일이나 읽기 실패면 닫힌다. 편집은 줄 세워 저장한다. */
function ArgInput(props: { harness: Harness; disabled: boolean }) {
  const key = () => `launchArgs.${props.harness}` as const;
  const known = () => Array.isArray(coreValues()?.[key()]);
  // 읽기가 끝나고 실패가 없고 이 하니스의 값이 있을 때만 연다. 앞 화면의 값으로 열지 않는다.
  const readable = () => coreReady() && known() && !coreFailure();
  const args = () => (readable() ? ((coreValues()![key()] as string[]) ?? []) : []);
  const fail = (e: unknown) => void toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(e) }) });
  const off = () => props.disabled || !readable();
  return (
    <div class="argin" classList={{ off: off() }} data-probe={`settings.args.${props.harness}`}>
      <For each={args()}>
        {(a, i) => (
          <span class="tok">
            {a}
            <button
              type="button"
              class="tx"
              title={t('settings.launchArgs.remove')}
              disabled={off()}
              onClick={() => {
                // 위치는 누른 순간의 값이다. 대기열에서 실행될 때는 앞 편집으로 칩이 옮겨졌을 수 있다.
                const at = i();
                void editLaunchArgs(props.harness, (cur) => removeAt(cur, at, a)).catch(fail);
              }}
            >
              ×
            </button>
          </span>
        )}
      </For>
      <input
        placeholder={t('settings.launchArgs.placeholder')}
        disabled={off()}
        onKeyDown={(e) => {
          if (e.key !== 'Enter') return;
          const input = e.currentTarget;
          const raw = input.value;
          input.value = '';
          if (raw.trim() === '') return;
          // 저장하지 못했으면(읽기 시한 초과 등) 친 인자를 입력칸에 돌려준다 — 그 사이 새로 친 글이 있으면 건드리지 않는다.
          void editLaunchArgs(props.harness, (cur) => addToken(cur, raw)).catch((err) => {
            if (input.value === '') input.value = raw;
            fail(err);
          });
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
  const path = () => {
    const p = info()?.path;
    return p ? displayPath(p) : t('settings.binary.missing');
  };
  const skillText = () => {
    const s = skills();
    if (s.total === 0) return t('settings.skills.missing');
    if (s.installed === s.total) return t('settings.skills.installed', { n: s.total });
    if (s.installed === 0) return t('settings.skills.missing');
    return t('settings.skills.partial', { n: s.installed, total: s.total });
  };
  return (
    <Section title={harnessName(props.harness)}>
      <Row id={`binary.${props.harness}`} name={t('settings.row.binary')} desc={t('settings.row.binary.desc')}>
        <span class="v">{version() ? `${path()} · ${version()}` : path()}</span>
      </Row>
      {/* opencode와 hermes는 모델 프로바이더마다 로그인이 따로라 상태 하나로 말할 수 없다. */}
      <Show when={props.harness !== 'opencode' && props.harness !== 'hermes'}>
        <Row id={`login.${props.harness}`} name={t('settings.row.login')} desc={t('settings.row.login.desc')}>
          <span class="v">{info()?.loggedIn ? t('settings.login.yes') : t('settings.login.no')}</span>
        </Row>
      </Show>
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
