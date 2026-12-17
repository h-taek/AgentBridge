// 오른쪽 Git 패널의 몸(spec/02 6.6절, 목업 05 .gitv). 위(브랜치 · 커밋 메시지 · 커밋 단추 · 두 묶음)와 아래(Graph)가 패널을
// 반씩 나눠 각자 스크롤한다. 파일을 누르면 가운데에 그 파일의 diff 탭이 열린다.
import { For, Match, Show, Switch, createEffect, createMemo, createSignal, onCleanup } from 'solid-js';
import { t } from '../../i18n';
import { openMenu, openPopover, type MenuItem } from '../../overlays';
import { openDiffTab, state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { Icon } from '../../ui/icons';
import type { Change, CommitMode } from './api';
import { askAgentForMessage, commit, pathsOf, stage, unstage } from './actions';
import { BranchPicker } from './BranchPicker';
import { GraphView } from './GraphView';
import { rootsOf } from '../files/roots';
import { handleFor, type GitHandle } from './model';
import { acquireWatch, coveredByFileWatch } from './watcher';
import { FileRow } from './FileRow';
import { BranchIcon, MinusIcon, PlusIcon } from './icons';
import './git.css';

const MODES: { id: CommitMode; label: string }[] = [
  { id: 'commit', label: 'git.commit.commit' },
  { id: 'commit-push', label: 'git.commit.commitPush' },
  { id: 'commit-sync', label: 'git.commit.commitSync' },
  { id: 'amend', label: 'git.commit.amend' },
  { id: 'amend-push', label: 'git.commit.amendPush' },
];

/** 지금 초점 워크스페이스에서 열려 있는 diff 탭의 짚음. 그 파일 줄을 고른 줄로 보인다. */
function activeDiff(workspacePath: string): { source: string; cwd: string; path: string; sha?: string } | null {
  const w = state.workspaces.find((x) => x.path === workspacePath);
  const g = w?.groups[w.focusGroupId];
  const tab = g?.tabs.find((x) => x.id === g.activeTabId);
  return tab?.kind === 'diff' ? (tab.data as { source: string; cwd: string; path: string; sha?: string }) : null;
}

function Group(props: {
  probe: string;
  label: string;
  items: Change[];
  kind: 'stage' | 'unstage';
  handle: GitHandle;
  source: 'worktree' | 'staged';
}) {
  const [open, setOpen] = createSignal(true);
  const diff = () => activeDiff(props.handle.workspacePath);
  const all = () => (props.kind === 'stage' ? stage(props.handle, null) : unstage(props.handle, null));
  const one = (c: Change) => {
    const paths = pathsOf(c);
    return props.kind === 'stage' ? stage(props.handle, paths) : unstage(props.handle, paths);
  };
  return (
    <Show when={props.items.length > 0}>
      <div class="sec" data-probe={props.probe} onClick={() => setOpen(!open())}>
        <Chevron dir={open() ? 'down' : 'right'} kind="toggle" class="cv" />
        {props.label}
        <span class="n">{props.items.length}</span>
        <span class="sp" />
        <button
          type="button"
          class="sa"
          data-probe={`${props.probe}.all`}
          title={t(props.kind === 'stage' ? 'git.action.stageAll' : 'git.action.unstageAll')}
          onClick={(e) => {
            e.stopPropagation();
            void all();
          }}
        >
          {props.kind === 'stage' ? <PlusIcon /> : <MinusIcon />}
        </button>
      </div>
      <Show when={open()}>
        <For each={props.items}>
          {(c) => (
            <FileRow
              change={c}
              on={diff()?.source === props.source && diff()?.cwd === props.handle.cwd && diff()?.path === c.path}
              action={{ kind: props.kind, run: () => void one(c) }}
              onOpen={() => openDiffTab({ source: props.source, cwd: props.handle.cwd, path: c.path })}
            />
          )}
        </For>
      </Show>
    </Show>
  );
}

export function GitBody(props: { workspacePath: string; cwd: string }) {
  const h = createMemo(() => handleFor(props.cwd, props.workspacePath));
  // 패널이 이 폴더를 보는 동안 저장소 감시를 건다. 패널이 닫히거나 폴더가 바뀌면 푼다.
  createEffect(() => {
    const cwd = props.cwd;
    // 열린 워크스페이스 뿌리 안이면 D4 파일 감시가 작업 파일 변경을 알린다. 밖(격리 서브의 worktree)이면 git 감시가 직접 본다.
    onCleanup(acquireWatch(cwd, !coveredByFileWatch(cwd, rootsOf(props.workspacePath))));
    void h().refresh();
  });
  return (
    <div class="gitv" data-probe="git.panel">
      <Switch>
        <Match when={h().view.error}>
          {(e) => (
            <div class="gstate" data-probe="git.state">
              {e().reason === 'not-a-repo'
                ? t('git.state.notRepo')
                : e().kind === 'tool-missing'
                  ? t('git.state.toolMissing')
                  : t('git.state.failed', [e().message])}
            </div>
          )}
        </Match>
        <Match when={h().view.status}>
          <Loaded handle={h()} />
        </Match>
      </Switch>
    </div>
  );
}

function Loaded(props: { handle: GitHandle }) {
  const h = () => props.handle;
  const status = () => h().view.status!;
  const branchLabel = () => status().branch.head ?? `${t('git.branch.detached')} ${status().branch.oid?.slice(0, 7) ?? ''}`.trim();
  const canCommit = () => status().staged.length > 0 && !h().view.busy;

  const openBranches = (e: MouseEvent) => {
    const anchor = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const close = openPopover(anchor, () => <BranchPicker handle={h()} close={() => close()} />, { frame: 'plain', probe: 'overlay.branch' });
  };
  const openModes = async (e: MouseEvent) => {
    const anchor = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const items: MenuItem[] = [
      { id: 'commit', label: t('git.commit.commit'), checked: true },
      { id: 'commit-push', label: t('git.commit.commitPush') },
      { id: 'commit-sync', label: t('git.commit.commitSync') },
      { separator: true },
      { id: 'amend', label: t('git.commit.amend') },
      { id: 'amend-push', label: t('git.commit.amendPush') },
    ];
    const id = await openMenu(anchor, items, { align: 'right', probe: 'overlay.commit' });
    if (id && MODES.some((m) => m.id === id)) void commit(h(), id as CommitMode);
  };

  return (
    <>
      <div class="gtop" data-probe="git.top">
        <div class="br">
          <button type="button" class="bn" title={t('git.branch.title')} data-probe="git.branch" onClick={openBranches}>
            <BranchIcon />
            {branchLabel()}
            <Chevron dir="down" kind="dropdown" />
          </button>
        </div>
        <div class="msg">
          <textarea
            data-probe="git.msg"
            placeholder={t('git.msg.placeholder')}
            value={h().view.message}
            onInput={(e) => h().setMessage(e.currentTarget.value)}
          />
          <button
            type="button"
            class="gen"
            data-probe="git.gen"
            title={t('git.msg.generate')}
            onClick={() => void askAgentForMessage(h().workspacePath)}
          >
            <Icon name="spark" size={15} />
          </button>
        </div>
        <div class="cbtn" classList={{ off: !canCommit() }} data-probe="git.commit" aria-disabled={!canCommit()}>
          <button type="button" class="m" data-probe="git.commit.main" onClick={() => void commit(h(), 'commit')}>
            <Icon name="check" size={14} />
            {t('git.commit.commit')}
          </button>
          <button type="button" class="dd" data-probe="git.commit.modes" title={t('git.commit.modes')} onClick={openModes}>
            <Chevron dir="down" kind="dropdown" />
          </button>
        </div>
        <Group
          probe="git.section.staged"
          label={t('git.section.staged')}
          items={status().staged}
          kind="unstage"
          source="staged"
          handle={h()}
        />
        <Group
          probe="git.section.changes"
          label={t('git.section.changes')}
          items={status().changes}
          kind="stage"
          source="worktree"
          handle={h()}
        />
      </div>
      <GraphView handle={h()} />
    </>
  );
}
