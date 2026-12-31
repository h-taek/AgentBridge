// 브랜치 목록(목업 11 branch): 맨 위 찾기 칸, '브랜치'(지금 것 ✓), '원격 브랜치', 맨 아래 '새 브랜치 만들기'.
// 옮기기가 막힌 상태(도는 세션 · 충돌 처리 중 · 커밋하지 않은 변경)면 이유를 보이고 지역·원격 브랜치 줄은 꺼진다.
// 다른 워크스페이스(worktree)에 걸린 브랜치는 꺼지지 않는다 — 누르면 그 워크스페이스를 연다.
import { For, Show, createMemo, createSignal, onMount } from 'solid-js';
import { t } from '../../i18n';
import { Icon } from '../../ui/icons';
import { gitBranches, type Branches } from './api';
import { switchTo, type SwitchTarget } from './actions';
import { canSwitchBranch, type SwitchCheck } from './guard';
import type { GitHandle } from './model';

interface Item {
  key: string;
  label: string;
  target: SwitchTarget;
  current: boolean;
  /** 막힘으로 꺼진 줄. */
  off: boolean;
  hint?: string;
}

/** 목록 줄을 만든다. 순수 함수로 둬 막힘·worktree 처리를 따로 잴 수 있게 한다. */
export function buildItems(b: Branches, query: string, guard: SwitchCheck | null): { local: Item[]; remote: Item[] } {
  const q = query.trim().toLowerCase();
  const blocked = guard !== null && !guard.ok;
  const match = (name: string) => !q || name.toLowerCase().includes(q);
  const local: Item[] = b.local
    .filter((l) => match(l.name))
    .map((l) => ({
      key: `l:${l.name}`,
      label: l.name,
      target: { kind: 'local', name: l.name, worktree: l.worktree },
      current: l.name === b.current,
      off: blocked && !l.worktree && l.name !== b.current,
      hint: l.worktree ? t('git.branch.elsewhere') : undefined,
    }));
  const remote: Item[] = b.remote
    .filter((r) => match(r.name))
    .map((r) => {
      const localName = r.name.slice(r.name.indexOf('/') + 1);
      // 같은 이름이라도 그 원격 브랜치를 따르는 지역 브랜치일 때만 그 브랜치가 걸린 워크스페이스를 연다.
      const worktree = b.local.find((l) => l.name === localName && l.upstream === r.name)?.worktree ?? null;
      return {
        key: `r:${r.name}`,
        label: r.name,
        target: { kind: 'remote', name: r.name, worktree },
        current: false,
        off: blocked && !worktree,
        hint: worktree ? t('git.branch.elsewhere') : undefined,
      };
    });
  return { local, remote };
}

export function BranchPicker(props: { handle: GitHandle; close: () => void }) {
  let input!: HTMLInputElement;
  const [branches, setBranches] = createSignal<Branches | null>(null);
  const [guard, setGuard] = createSignal<SwitchCheck | null>(null);
  const [query, setQuery] = createSignal('');
  const [naming, setNaming] = createSignal(false);
  const [hi, setHi] = createSignal(0);

  onMount(() => {
    input.focus();
    void gitBranches(props.handle.cwd).then(setBranches, () => setBranches({ current: null, local: [], remote: [] }));
    void canSwitchBranch(props.handle.workspacePath, props.handle.cwd).then(setGuard);
  });

  const items = createMemo(() => (branches() ? buildItems(branches()!, query(), guard()) : { local: [], remote: [] }));
  /** 키보드로 오가는 줄(꺼진 줄은 건너뛴다). 마지막은 '새 브랜치 만들기'. */
  const flat = createMemo<(Item | 'create')[]>(() => [
    ...items().local.filter((i) => !i.off),
    ...items().remote.filter((i) => !i.off),
    'create',
  ]);

  const choose = (item: Item) => {
    if (item.off || item.current) {
      if (item.current) props.close();
      return;
    }
    props.close();
    void switchTo(props.handle, item.target);
  };
  const startNaming = () => {
    setNaming(true);
    setQuery('');
    input.focus();
  };
  const create = () => {
    const name = query().trim();
    if (!name) return;
    props.close();
    void switchTo(props.handle, { kind: 'new', name });
  };
  const activate = () => {
    if (naming()) return create();
    const row = flat()[hi()];
    if (row === 'create') startNaming();
    else if (row) choose(row);
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.isComposing) return;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      setHi((i) => Math.max(0, Math.min(flat().length - 1, i + (e.key === 'ArrowDown' ? 1 : -1))));
    } else if (e.key === 'Enter') {
      e.preventDefault();
      activate();
    }
  };

  const Row = (p: { item: Item }) => (
    <div
      class="it"
      classList={{ hi: flat()[hi()] === p.item, off: p.item.off }}
      data-probe="git.branch.item"
      onMouseEnter={() => {
        const i = flat().indexOf(p.item);
        if (i >= 0) setHi(i);
      }}
      onClick={() => choose(p.item)}
    >
      <span class="ck">
        <Show when={p.item.current}>
          <Icon name="check" size={14} />
        </Show>
      </span>
      <span class="lb">{p.item.label}</span>
      <Show when={p.item.hint}>
        <span class="k">{p.item.hint}</span>
      </Show>
    </div>
  );

  return (
    <div class="gbp" data-probe="git.branch.list">
      <div class="find" data-probe="git.branch.find">
        <Icon name="search" size={14} />
        <input
          ref={input}
          value={query()}
          placeholder={naming() ? t('git.branch.newName') : t('git.branch.find')}
          onInput={(e) => {
            setQuery(e.currentTarget.value);
            setHi(0);
          }}
          onKeyDown={onKey}
        />
      </div>
      <Show when={!naming()}>
        <Show when={guard() && !guard()!.ok ? (guard() as { ok: false; reason: string }).reason : null}>
          {(reason) => <div class="note" data-probe="git.branch.blocked">{reason()}</div>}
        </Show>
        <Show when={items().local.length > 0}>
          <div class="hd">{t('git.branch.local')}</div>
          <For each={items().local}>{(item) => <Row item={item} />}</For>
        </Show>
        <Show when={items().remote.length > 0}>
          <Show when={items().local.length > 0}>
            <div class="sep" />
          </Show>
          <div class="hd">{t('git.branch.remote')}</div>
          <For each={items().remote}>{(item) => <Row item={item} />}</For>
        </Show>
        <Show when={branches() && items().local.length + items().remote.length === 0}>
          <div class="none">{t('git.branch.none')}</div>
        </Show>
        <div class="sep" />
        <div
          class="it"
          classList={{ hi: flat()[hi()] === 'create' }}
          data-probe="git.branch.create"
          onMouseEnter={() => setHi(flat().length - 1)}
          onClick={startNaming}
        >
          <span class="ck" />
          <span class="lb">{t('git.branch.create')}</span>
        </div>
      </Show>
    </div>
  );
}
