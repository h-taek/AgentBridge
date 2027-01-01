import { nameOf } from '../../core/ref';
// 오른쪽 패널 GitHub 쪽의 몸(spec/02 6.7절, 목업 06 .ghv). VS Code GitHub Pull Requests and Issues 확장처럼, 초점 워크스페이스
// 레포의 PR 세 묶음과 이슈 두 묶음을 보인다. PR 줄을 누르면 가운데 PR 탭, 펼치면 Description과 바뀐 파일(누르면 diff 탭),
// 줄에 올리면 Checkout. 이슈 줄에 올리면 Start Working on Issue. 이름은 그 확장의 영어 공식 이름이다.
import { For, Match, Show, Switch, createEffect, createSignal, on, onCleanup, onMount } from 'solid-js';
import { t } from '../../i18n';
import { openDiffTab, state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { LoadMore } from '../../ui/loadMore';
import { Icon } from '../../ui/icons';
import { checkoutPr, openPrTab, startWorkingOnIssue } from './actions';
import type { DiffSource } from '../../state/model';
import { MAX, type Checks, type IssueItem, type PrFile, type PrItem } from './api';
import { BranchIcon, IssueIcon, PlayIcon, PrIcon } from './icons';
import { handleFor, type GithubHandle, type GroupId } from './model';
import './github.css';

/** 지금 초점 워크스페이스의 고른 탭. 그 PR·파일 줄을 고른 줄로 보인다. */
function activeTab(workspacePath: string): { kind: string; data: Record<string, unknown> } | null {
  const w = state.workspaces.find((x) => x.path === workspacePath);
  const g = w?.groups[w.focusGroupId];
  const tab = g?.tabs.find((x) => x.id === g.activeTabId);
  return tab ? { kind: tab.kind, data: tab.data as Record<string, unknown> } : null;
}

const MARK: Record<Exclude<Checks, 'none'>, { glyph: string; cls: string; label: string }> = {
  unreadable: { glyph: '?', cls: 'unk', label: 'github.pr.checks.unreadable' },
  passed: { glyph: '✓', cls: 'ok', label: 'github.pr.checks.passed' },
  pending: { glyph: '●', cls: 'run', label: 'github.pr.checks.pending' },
  failed: { glyph: '✕', cls: 'no', label: 'github.pr.checks.failed' },
};

const basename = nameOf;

function FileRow(props: { h: GithubHandle; number: number; file: PrFile }) {
  const on = () => {
    const a = activeTab(props.h.workspacePath);
    return a?.kind === 'diff' && a.data.source === 'pr' && a.data.cwd === props.h.cwd && a.data.number === props.number && a.data.path === props.file.path;
  };
  return (
    <div
      class="gf2"
      classList={{ on: on() }}
      title={props.file.path}
      data-probe="github.pr.file"
      onClick={() =>
        // 열린 저장소(`repo`)를 함께 실어 diff 탭이 그 저장소의 PR만 읽게 한다(탭 데이터가 그대로 저장·복원된다).
        openDiffTab({ source: 'pr', cwd: props.h.cwd, path: props.file.path, number: props.number, repo: props.h.repo() } as DiffSource)
      }
    >
      <Icon name="file" size={13} />
      <span class="t">{basename(props.file.path)}</span>
      <span class="pm">
        <Show when={props.file.additions > 0}>
          <i class="a">+{props.file.additions}</i>
        </Show>
        <Show when={props.file.deletions > 0}>
          <i class="d">−{props.file.deletions}</i>
        </Show>
      </span>
      <span class="g" classList={{ m: props.file.status === 'M' || props.file.status === 'R', a: props.file.status === 'A', d: props.file.status === 'D' }}>
        {props.file.status}
      </span>
    </div>
  );
}

function PrRow(props: { h: GithubHandle; group: GroupId; pr: PrItem }) {
  const key = () => `${props.group}:${props.pr.number}`;
  const open = () => props.h.view.expanded[key()] === true;
  const files = () => props.h.view.files[props.pr.number];
  const active = () => {
    const a = activeTab(props.h.workspacePath);
    return a?.kind === 'pr' && a.data.cwd === props.h.cwd && a.data.number === props.pr.number;
  };
  const openTab = () => openPrTab(props.h.workspacePath, props.h.cwd, props.pr.number, props.h.repo(), props.pr.title);
  return (
    <>
      <div class="gi" classList={{ open: open(), on: active() }} data-probe="github.pr.row" data-number={props.pr.number} onClick={openTab}>
        <span
          class="tw"
          data-probe="github.pr.toggle"
          onClick={(e) => {
            e.stopPropagation();
            props.h.toggleRow(key(), props.pr.number);
          }}
        >
          <Chevron dir={open() ? 'down' : 'right'} kind="toggle" class="cv" />
        </span>
        <span class="ico">
          <PrIcon />
        </span>
        <span class="t">
          <b>#{props.pr.number}</b> {props.pr.title}
        </span>
        <Show when={props.pr.checks !== 'none' && MARK[props.pr.checks as Exclude<Checks, 'none'>]}>
          {(m) => (
            <span class={`ck ${m().cls}`} title={t(m().label)} data-probe="github.pr.checks" data-state={props.pr.checks}>
              {m().glyph}
            </span>
          )}
        </Show>
        <button
          type="button"
          class="act"
          title={t('github.pr.checkout')}
          data-probe="github.pr.checkout"
          onClick={(e) => {
            e.stopPropagation();
            void checkoutPr(props.h.workspacePath, props.h.cwd, props.pr.number, props.h.repo());
          }}
        >
          <BranchIcon />
        </button>
      </div>
      <Show when={open()}>
        <div class="gsub" data-probe="github.pr.sub">
          <div class="gf2" data-probe="github.pr.description" onClick={openTab}>
            <Icon name="file" size={13} />
            <span class="t">{t('github.pr.description')}</span>
          </div>
          <Switch>
            <Match when={files()?.state === 'ready' && (files() as { items: PrFile[] }).items}>
              {(items) => <For each={items()}>{(f) => <FileRow h={props.h} number={props.pr.number} file={f} />}</For>}
            </Match>
            <Match when={files()?.state === 'error' && (files() as { message: string }).message}>
              {(m) => <div class="gmsg">{t('github.pr.filesFailed', [m()])}</div>}
            </Match>
            <Match when={true}>
              <div class="gmsg">{t('github.pr.filesLoading')}</div>
            </Match>
          </Switch>
        </div>
      </Show>
    </>
  );
}

function IssueRow(props: { h: GithubHandle; issue: IssueItem }) {
  return (
    <div class="gi" data-probe="github.issue.row" data-number={props.issue.number}>
      <span class="tw" />
      <span class="ico">
        <IssueIcon />
      </span>
      <span class="t">
        <b>#{props.issue.number}</b> {props.issue.title}
      </span>
      <For each={props.issue.labels}>
        {(l) => (
          <span class="lb" data-probe="github.issue.label">
            {l.name}
          </span>
        )}
      </For>
      <button
        type="button"
        class="act"
        title={t('github.issue.start')}
        data-probe="github.issue.start"
        onClick={() => void startWorkingOnIssue(props.h.workspacePath, props.h.cwd, props.issue.number, props.h.repo())}
      >
        <PlayIcon />
      </button>
    </div>
  );
}

function Group(props: { h: GithubHandle; id: GroupId; count: number; children: import('solid-js').JSX.Element }) {
  const open = () => props.h.view.groups[props.id];
  return (
    <>
      <div class="gg" classList={{ open: open() }} data-probe="github.group" data-group={props.id} onClick={() => props.h.toggleGroup(props.id)}>
        <Chevron dir={open() ? 'down' : 'right'} kind="toggle" class="cv" />
        {t(`github.group.${props.id}`)}
        <span class="n">{props.count}</span>
      </div>
      <Show when={open()}>
        <div class="gb">
          {props.children}
          <Show when={props.h.hasMore(props.id)}>
            <Show
              when={props.h.canGrow(props.id)}
              fallback={
                <div class="gnote" data-probe="github.limit">
                  {t('github.limit', [MAX])}
                </div>
              }
            >
              <LoadMore
                load={() => props.h.loadMore(props.id)}
                watch={() => (props.h.view.loadingMore[props.id] ? null : props.h.view.limits[props.id])}
                probe="github.more"
                class="gmore"
              />
            </Show>
          </Show>
        </div>
      </Show>
    </>
  );
}

export function GithubBody(props: { workspacePath: string; cwd: string }) {
  const h = () => handleFor(props.cwd, props.workspacePath);
  const onFocus = () => h().onFocus();
  // 패널을 열 때, 그리고 보는 폴더가 바뀔 때(다른 워크스페이스·격리 서브) 그 레포를 읽는다.
  createEffect(on(() => props.cwd, () => void h().refresh()));
  onMount(() => window.addEventListener('focus', onFocus));
  onCleanup(() => window.removeEventListener('focus', onFocus));

  const repoName = () => {
    const r = h().view.data?.repo;
    return r ? `${r.owner}/${r.name}` : '';
  };
  // 저장소 주인의 프로필 사진(GitHub이 `<주인>.png`로 준다). 못 불러오면 GitHub 아이콘을 둔다.
  const ownerAvatar = () => {
    const r = h().view.data?.repo;
    return r ? `https://${r.host}/${encodeURIComponent(r.owner)}.png?size=48` : null;
  };
  const [brokenAvatar, setBrokenAvatar] = createSignal<string | null>(null);
  /** 로그인·gh·원격 안내는 목록 대신 보이고, 그 밖의 오류는 목록 위에 얹는다. */
  const blocking = () => {
    const g = h().view.guide;
    return g !== null && g.kind !== 'error' ? g : null;
  };

  return (
    <div class="ghv" data-probe="github.panel">
      <div class="ghh" data-probe="github.head">
        <Show when={ownerAvatar() !== brokenAvatar() && ownerAvatar()} fallback={<Icon name="github" size={15} />}>
          {(src) => (
            <img class="ava" src={src()} alt="" data-probe="github.avatar" onError={() => setBrokenAvatar(src())} />
          )}
        </Show>
        <b data-probe="github.repo">{repoName()}</b>
        <span class="sp" />
        <button type="button" class="ib" title={t('github.head.refresh')} data-probe="github.refresh" onClick={() => void h().refresh()}>
          <Icon name="reload" size={14} />
        </button>
      </div>
      <Show when={blocking()}>
        {(g) => (
          <div class="ghmsg" data-probe="github.guide" data-kind={g().kind}>
            <div>{g().message}</div>
            <Show when={g().kind === 'login'}>
              <div class="hint">{t('github.guide.loginHint')}</div>
              <code>{t('github.guide.loginCmd')}</code>
            </Show>
          </div>
        )}
      </Show>
      <Show when={!blocking()}>
        <Show when={h().view.guide}>{(g) => <div class="ghmsg" data-probe="github.guide" data-kind="error">{g().message}</div>}</Show>
        <Show when={h().view.data}>
          {(d) => (
            <>
              <div class="gsec" data-probe="github.section">{t('github.section.pullRequests')}</div>
              <Group h={h()} id="waiting" count={d().waiting.length}>
                <For each={d().waiting}>{(pr) => <PrRow h={h()} group="waiting" pr={pr} />}</For>
              </Group>
              <Group h={h()} id="created" count={d().created.length}>
                <For each={d().created}>{(pr) => <PrRow h={h()} group="created" pr={pr} />}</For>
              </Group>
              <Group h={h()} id="open" count={d().open.length}>
                <For each={d().open}>{(pr) => <PrRow h={h()} group="open" pr={pr} />}</For>
              </Group>
              <div class="gsec" data-probe="github.section">{t('github.section.issues')}</div>
              <Group h={h()} id="mine" count={d().mine.length}>
                <For each={d().mine}>{(i) => <IssueRow h={h()} issue={i} />}</For>
              </Group>
              <Group h={h()} id="createdIssues" count={d().createdIssues.length}>
                <For each={d().createdIssues}>{(i) => <IssueRow h={h()} issue={i} />}</For>
              </Group>
            </>
          )}
        </Show>
      </Show>
    </div>
  );
}
