// 새 세션 화면의 고르기 두 가지(목업 11 · folder, model). 오버레이 팝오버에 그리고, 모양은 Claude 앱의 프로젝트·모델 고르기다.
import { For, Show, createMemo, createSignal, onMount } from 'solid-js';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import type { Harness } from '@agentbridge/ui/protocol';
import { t } from '../../i18n';
import { openPopover, toast } from '../../overlays';
import { state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { StatusDot } from '../../ui/dot';
import { Icon } from '../../ui/icons';
import { catalog, failure, loading } from './catalog';
import { effortPick, harness, modelPick, pickHarness, setEffortPick, setModelPick } from './draft';
import { HARNESSES, HARNESS_NAME, resolvePick, splitModels } from './model';

const MODEL_MENU_WIDTH = 260;

export function effortLabel(effort: string): string {
  const key = `newSession.effort.${effort}`;
  const text = t(key);
  return text === key ? effort : text;
}

/** 지금 하니스의 모델 행. 아직 못 받았으면 빈 목록. */
export function currentRows() {
  return catalog().models[harness()]?.models ?? [];
}

export function currentPick() {
  return resolvePick(currentRows(), modelPick(), effortPick());
}

/** 설치 상태를 받은 뒤 실행 파일을 못 찾은 하니스. 받기 전에는 막지 않는다. */
export function isMissing(h: Harness): boolean {
  const info = catalog().install[h];
  return info !== undefined && info.path === undefined;
}

// ─── 폴더 ───

export function openFolderPicker(anchor: DOMRect, onPick: (path: string) => void): void {
  const close = openPopover(anchor, () => <FolderList close={() => close()} onPick={onPick} />);
}

function FolderList(props: { close: () => void; onPick: (path: string) => void }) {
  let input!: HTMLInputElement;
  const [query, setQuery] = createSignal('');
  const [hi, setHi] = createSignal(0);
  const list = createMemo(() => {
    const q = query().trim().toLowerCase();
    return state.workspaces.filter((w) => !q || w.title.toLowerCase().includes(q) || w.path.toLowerCase().includes(q));
  });
  onMount(() => input.focus());

  const chooseDirectory = async () => {
    props.close();
    try {
      const dir = await openDialog({ directory: true, multiple: false });
      if (typeof dir === 'string') props.onPick(dir);
    } catch (e) {
      void toast({ kind: 'error', message: t('newSession.err.folder', [e instanceof Error ? e.message : String(e)]) });
    }
  };
  const pick = (path: string) => {
    props.close();
    props.onPick(path);
  };
  const activate = (i: number) => {
    if (i === 0) void chooseDirectory();
    else {
      const w = list()[i - 1];
      if (w) pick(w.path);
    }
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.isComposing) return;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      setHi((i) => Math.max(0, Math.min(list().length, i + (e.key === 'ArrowDown' ? 1 : -1))));
    } else if (e.key === 'Enter') {
      e.preventDefault();
      activate(hi());
    }
  };

  return (
    <div class="nsp folder" data-probe="new-session.folder-list">
      <div class="find">
        <Icon name="search" />
        <input
          ref={input}
          type="text"
          spellcheck={false}
          placeholder={t('newSession.folder.search')}
          value={query()}
          onInput={(e) => {
            setQuery(e.currentTarget.value);
            setHi(0);
          }}
          onKeyDown={onKey}
        />
      </div>
      <div class="it" classList={{ hi: hi() === 0 }} onMouseEnter={() => setHi(0)} onClick={() => void chooseDirectory()}>
        <span class="ic">
          <FolderPlus />
        </span>
        <span class="lb">{t('newSession.folder.open')}</span>
      </div>
      <For each={list()}>
        {(w, i) => (
          <div class="it" classList={{ hi: hi() === i() + 1 }} title={w.path} onMouseEnter={() => setHi(i() + 1)} onClick={() => pick(w.path)}>
            <span class="ic">
              <Icon name="folder" />
            </span>
            <span class="lb">{w.title}</span>
          </div>
        )}
      </For>
      <Show when={list().length === 0 && query().trim() !== ''}>
        <div class="empty">{t('newSession.folder.noMatch')}</div>
      </Show>
    </div>
  );
}

function FolderPlus() {
  return (
    <svg class="i" width="16" height="16" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2h8.5A1.5 1.5 0 0 1 21 8.5v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z" />
      <path d="M12 10.5v5M9.5 13h5" />
    </svg>
  );
}

// ─── 하니스 · 모델 · 추론 강도 ───

/** 메뉴 오른쪽 끝을 단추 오른쪽 끝에 맞춘다(목업 11 · model). */
export function openModelPicker(anchor: DOMRect): void {
  const at = new DOMRect(anchor.right - MODEL_MENU_WIDTH, anchor.y, MODEL_MENU_WIDTH, anchor.height);
  const close = openPopover(at, () => <ModelMenu close={() => close()} />);
}

type Sub = { kind: 'harness' | 'effort' | 'more'; top: number };

function ModelMenu(props: { close: () => void }) {
  let root!: HTMLDivElement;
  const [sub, setSub] = createSignal<Sub | null>(null);
  const rows = () => currentRows();
  const split = createMemo(() => splitModels(rows()));
  const pick = () => currentPick();
  const efforts = () => pick().model?.efforts ?? [];
  onMount(() => root.focus({ preventScroll: true }));
  const emptyText = () => {
    const why = failure() ?? catalog().models[harness()]?.error;
    if (why) return t('newSession.model.failed', [why]);
    return loading() ? t('newSession.model.loading') : t('newSession.model.none');
  };

  const toggle = (kind: Sub['kind'], row: HTMLElement) => setSub((s) => (s?.kind === kind ? null : { kind, top: row.offsetTop - 4 }));
  /** 모델을 고르기 전 상태로 돌아간다: 모델·effort를 보내지 않는다. */
  const chooseDefault = () => {
    setModelPick(null);
    setEffortPick(null);
    props.close();
  };
  const chooseModel = (id: string) => {
    setModelPick(id);
    props.close();
  };
  const onKey = (e: KeyboardEvent) => {
    const n = /^[1-9]$/.test(e.key) ? Number(e.key) : 0;
    const m = n ? split().main[n - 1] : undefined;
    if (m) {
      e.preventDefault();
      e.stopPropagation();
      chooseModel(m.id);
    }
  };

  return (
    <div ref={root} class="nsp model" tabindex={-1} data-probe="new-session.model-list" onKeyDown={onKey}>
      <div class="it" classList={{ hi: sub()?.kind === 'harness' }} onClick={(e) => toggle('harness', e.currentTarget)}>
        <span>{t('newSession.model.harness')}</span>
        <span class="rt v">
          <StatusDot harness={harness()} activity="idle" size={16} />
          {HARNESS_NAME[harness()]}
          <Chevron dir="right" kind="dropdown" />
        </span>
      </div>
      <div class="sep" />
      <div class="hd2">{t('newSession.model.head')}</div>
      <div class="it" onClick={chooseDefault}>
        <span class="lb">{t('newSession.model.default')}</span>
        <span class="rt n">
          <Show when={!pick().model}>
            <Icon name="check" />
          </Show>
        </span>
      </div>
      <For each={split().main}>
        {(m, i) => (
          <div class="it" onClick={() => chooseModel(m.id)}>
            <span class="lb">{m.id}</span>
            <span class="rt n">
              <Show when={pick().model?.id === m.id} fallback={i() < 9 ? i() + 1 : ''}>
                <Icon name="check" />
              </Show>
            </span>
          </div>
        )}
      </For>
      <Show when={split().main.length === 0}>
        <div class="empty">
          {emptyText()}
        </div>
      </Show>
      <Show when={efforts().length > 0}>
        <div class="sep" />
        <div class="it" classList={{ hi: sub()?.kind === 'effort' }} onClick={(e) => toggle('effort', e.currentTarget)}>
          <span>{t('newSession.model.effort')}</span>
          <span class="rt v">
            {pick().effort ? effortLabel(pick().effort!) : ''}
            <Chevron dir="right" kind="dropdown" />
          </span>
        </div>
      </Show>
      <Show when={split().more.length > 0}>
        <div class="sep" />
        <div class="it" classList={{ hi: sub()?.kind === 'more' }} onClick={(e) => toggle('more', e.currentTarget)}>
          <span>{t('newSession.model.more')}</span>
          <span class="rt v">
            <Chevron dir="right" kind="dropdown" />
          </span>
        </div>
      </Show>
      <Show when={sub()}>
        {(s) => (
          <div class="nsp-sub" style={{ top: `${s().top}px` }} data-probe="new-session.model-sub">
            <Show when={s().kind === 'harness'}>
              <For each={HARNESSES}>
                {(h) => (
                  <div
                    class="it"
                    classList={{ off: isMissing(h) }}
                    onClick={() => {
                      if (isMissing(h)) return;
                      pickHarness(h);
                      setSub(null);
                    }}
                  >
                    <StatusDot harness={h} activity="idle" size={16} />
                    <span class="lb">{HARNESS_NAME[h]}</span>
                    <span class="rt n">
                      <Show when={isMissing(h)} fallback={harness() === h ? <Icon name="check" /> : null}>
                        {t('newSession.harness.missing')}
                      </Show>
                    </span>
                  </div>
                )}
              </For>
            </Show>
            <Show when={s().kind === 'effort'}>
              <For each={efforts()}>
                {(e) => (
                  <div
                    class="it"
                    onClick={() => {
                      setEffortPick(e);
                      props.close();
                    }}
                  >
                    <span class="lb">{effortLabel(e)}</span>
                    <span class="rt n">{pick().effort === e ? <Icon name="check" /> : null}</span>
                  </div>
                )}
              </For>
            </Show>
            <Show when={s().kind === 'more'}>
              <For each={split().more}>
                {(m) => (
                  <div class="it" onClick={() => chooseModel(m.id)}>
                    <span class="lb">{m.id}</span>
                    <span class="rt n">{pick().model?.id === m.id ? <Icon name="check" /> : null}</span>
                  </div>
                )}
              </For>
            </Show>
          </div>
        )}
      </Show>
    </div>
  );
}
