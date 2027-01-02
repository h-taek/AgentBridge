// 새 세션 화면의 고르기 두 가지(목업 11 · folder, model). 오버레이 팝오버에 그리고, 모양은 Claude 앱의 프로젝트·모델 고르기다.
import { For, Show, createMemo, createSignal, onMount } from 'solid-js';
import { onlineHosts } from '../../core/devices';
import { displayPath, readRef, deviceOf, LOCAL, pathOf } from '../../core/ref';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { t } from '../../i18n';
import { openPopover, toast } from '../../overlays';
import { pickRemoteFolder } from '../../overlays/remote';
import { isNoFolder, scratchpadPath } from '../../shell/scratchpad';
import { state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { StatusDot } from '../../ui/dot';
import { HostMark } from '../../ui/HostMark';
import { Icon } from '../../ui/icons';
import { catalog, isMissing, refreshInstall } from './catalog';
import { effortPick, harness, modelPick, pickHarness, setEffortPick, setModelPick } from './draft';
import { HARNESSES, harnessName, resolvePick, splitModels } from './model';

export function effortLabel(effort: string): string {
  const key = `newSession.effort.${effort}`;
  const text = t(key);
  return text === key ? effort : text;
}

/** 고른 폴더의 기기. 하니스 · 모델 · 추론 강도는 그 기기의 것이다. */
export const pickedDevice = () => deviceOf(state.newSessionFolder);

/** 지금 하니스의 모델 행. 아직 못 받았으면 빈 목록. */
export function currentRows() {
  return catalog(pickedDevice()).models[harness()]?.models ?? [];
}

export function currentPick() {
  return resolvePick(currentRows(), modelPick(), effortPick());
}

// ─── 폴더 ───

export function openFolderPicker(anchor: DOMRect, onPick: (path: string) => void): void {
  const close = openPopover(anchor, () => <FolderList close={() => close()} onPick={onPick} />, { frame: 'plain', probe: 'overlay.folder' });
}

function FolderList(props: { close: () => void; onPick: (path: string) => void }) {
  let input!: HTMLInputElement;
  const [query, setQuery] = createSignal('');
  const [hi, setHi] = createSignal(0);
  // 맨 위는 '폴더 없음'(spec/02 2.9절, 이 기기와 붙은 호스트마다 하나), 구분선 아래 '폴더 열기' · 'SSH 호스트에서 열기', 그 아래 열린
  // 워크스페이스다. '폴더 없음' 워크스페이스는 아래 목록에 다시 넣지 않는다. 키보드 줄 번호는 이 순서다('폴더 없음'을 모르면 '폴더 열기'가 0).
  const noFolders = createMemo(() => [LOCAL, ...onlineHosts()].map(scratchpadPath).filter((p): p is string => p !== null));
  const openAt = () => noFolders().length;
  const fixed = () => openAt() + 2;
  const list = createMemo(() => {
    const q = query().trim().toLowerCase();
    return state.workspaces.filter(
      (w) => !isNoFolder(w.path) && (!q || [w.title, pathOf(w.path), displayPath(w.path)].some((s) => s.toLowerCase().includes(q))),
    );
  });
  onMount(() => input.focus());

  const chooseDirectory = async () => {
    props.close();
    try {
      const dir = await openDialog({ directory: true, multiple: false });
      if (typeof dir === 'string') props.onPick(readRef(dir));
    } catch (e) {
      void toast({ kind: 'error', message: t('newSession.err.folder', [e instanceof Error ? e.message : String(e)]) });
    }
  };
  const chooseRemote = async () => {
    props.close();
    const path = await pickRemoteFolder();
    if (path) props.onPick(path);
  };
  const pick = (path: string) => {
    props.close();
    props.onPick(path);
  };
  const activate = (i: number) => {
    if (i < openAt()) pick(noFolders()[i]);
    else if (i === openAt()) void chooseDirectory();
    else if (i === openAt() + 1) void chooseRemote();
    else {
      const w = list()[i - fixed()];
      if (w) pick(w.path);
    }
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.isComposing) return;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      setHi((i) => Math.max(0, Math.min(list().length + fixed() - 1, i + (e.key === 'ArrowDown' ? 1 : -1))));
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
      <For each={noFolders()}>
        {(sp, i) => (
          <div class="it" classList={{ hi: hi() === i() }} title={displayPath(sp)} onMouseEnter={() => setHi(i())} onClick={() => pick(sp)}>
            <span class="ic">
              <FolderOff />
            </span>
            <span class="lb">{t('shell.noFolder')}</span>
            <HostMark at={sp} />
          </div>
        )}
      </For>
      <Show when={noFolders().length > 0}>
        <div class="sep" />
      </Show>
      <div class="it" classList={{ hi: hi() === openAt() }} onMouseEnter={() => setHi(openAt())} onClick={() => void chooseDirectory()}>
        <span class="ic">
          <FolderPlus />
        </span>
        <span class="lb">{t('newSession.folder.open')}</span>
      </div>
      <div class="it" classList={{ hi: hi() === openAt() + 1 }} onMouseEnter={() => setHi(openAt() + 1)} onClick={() => void chooseRemote()}>
        <span class="ic">
          <Icon name="host" />
        </span>
        <span class="lb">{t('remote.openHost')}</span>
      </div>
      <For each={list()}>
        {(w, i) => (
          <div
            class="it"
            classList={{ hi: hi() === i() + fixed() }}
            title={displayPath(w.path)}
            onMouseEnter={() => setHi(i() + fixed())}
            onClick={() => pick(w.path)}
          >
            <span class="ic">
              <Icon name="folder" />
            </span>
            <span class="lb">{w.title}</span>
            <HostMark at={w.path} />
          </div>
        )}
      </For>
      <Show when={list().length === 0 && query().trim() !== ''}>
        <div class="empty">{t('newSession.folder.noMatch')}</div>
      </Show>
    </div>
  );
}

function FolderOff() {
  return (
    <svg class="i" width="16" height="16" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M3.5 7.5a2 2 0 0 1 2-2h4l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z" />
      <path d="M4 4l16 16" />
    </svg>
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
  const close = openPopover(anchor, () => <ModelMenu close={() => close()} />, { frame: 'plain', align: 'right', probe: 'overlay.model' });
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
    const why = catalog(pickedDevice()).failure ?? catalog(pickedDevice()).models[harness()]?.error;
    if (why) return t('newSession.model.failed', [why]);
    return catalog(pickedDevice()).loading ? t('newSession.model.loading') : t('newSession.model.none');
  };

  const toggle = (kind: Sub['kind'], row: HTMLElement) => {
    // 하니스 목록을 열 때마다 설치 상태를 다시 본다(앱을 연 채 설치한 하니스가 계속 미설치로 남지 않게).
    if (kind === 'harness' && sub()?.kind !== 'harness') void refreshInstall(pickedDevice());
    setSub((s) => (s?.kind === kind ? null : { kind, top: row.offsetTop - 4 }));
  };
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
          {harnessName(harness())}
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
      <div class="list">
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
      </div>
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
                    classList={{ off: isMissing(h, pickedDevice()) }}
                    onClick={() => {
                      if (isMissing(h, pickedDevice())) return;
                      pickHarness(h);
                      setSub(null);
                    }}
                  >
                    <StatusDot harness={h} activity="idle" size={16} />
                    <span class="lb">{harnessName(h)}</span>
                    <span class="rt n">
                      <Show when={isMissing(h, pickedDevice())} fallback={harness() === h ? <Icon name="check" /> : null}>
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
