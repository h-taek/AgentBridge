// 메모리 화면(spec/02 6.5절, 목업 08). 왼쪽은 목록(전역·프로젝트 전환과 묶음), 오른쪽은 고른 기억 문서다.
// 목록과 문서는 core 명령으로 받고, memory.changed가 오거나 다시 붙으면 목록을 다시 받는다.
// 틀(가운데 전체 화면과 X 닫기)은 이 화면 안에 둔다. 직전 화면 복귀는 close() 한 곳에 모은다.
import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from 'solid-js';
import type { MemoryDoc, MemoryEntry, MemoryPathsResult, MemoryScope } from '@agentbridge/ui/protocol';
import { on as onEvent, onReady } from '../../core/client';
import { t } from '../../i18n';
import { confirm, toast } from '../../overlays';
import { deviceOf, LOCAL } from '../../core/ref';
import { fsReveal } from '../../panels/files/api';
import { closeScreen, errorText, state } from '../../state/store';
import { Segmented, type SegmentedOption } from '../../ui/controls';
import { Icon } from '../../ui/icons';
import { MarkdownDoc } from '../../ui/markdown';
import { deleteMemory, listMemory, memoryPaths, readMemory, setMemoryPinned } from './api';
import { groupEntries, titleOf } from './model';
import './memory.css';

interface Target {
  scope: MemoryScope;
  name: string;
}

export function MemoryScreen() {
  const workspace = createMemo(() => state.workspaces.find((w) => w.path === state.focusPath) ?? null);
  const workspaceId = createMemo(() => workspace()?.workspaceId ?? null);

  const [scope, setScope] = createSignal<MemoryScope>('global');
  const [lists, setLists] = createSignal<{ global: MemoryEntry[]; project: MemoryEntry[] }>({ global: [], project: [] });
  const [paths, setPaths] = createSignal<MemoryPathsResult | null>(null);
  const [selected, setSelected] = createSignal<Target | null>(null);
  const [doc, setDoc] = createSignal<MemoryDoc | null>(null);
  // 목록을 다시 받은 횟수. 고른 문서는 목록이 바뀔 때마다 다시 읽는다(본문이 바뀌었을 수 있다).
  const [rev, setRev] = createSignal(0);
  const shown = createMemo(() => groupEntries(lists()[scope()]));
  const options = createMemo<SegmentedOption<MemoryScope>[]>(() => {
    const list: SegmentedOption<MemoryScope>[] = [
      { value: 'global', label: t('memory.scope.global'), extra: String(lists().global.length) },
    ];
    if (workspaceId()) {
      list.push({ value: 'project', label: workspace()?.title ?? '', extra: String(lists().project.length) });
    }
    return list;
  });

  let listSeq = 0;
  let docSeq = 0;
  let busy = false;

  async function load(): Promise<void> {
    const seq = ++listSeq;
    const wid = workspaceId();
    if (!wid) {
      setLists({ global: [], project: [] });
      setPaths(null);
      return;
    }
    try {
      const [list, folders] = await Promise.all([listMemory(wid), memoryPaths(wid)]);
      if (seq !== listSeq) return;
      setLists({ global: list.global, project: list.project });
      setPaths(folders);
      const cur = selected();
      if (cur && !list[cur.scope]?.some((e) => e.name === cur.name)) setSelected(null);
      setRev((n) => n + 1);
    } catch (e) {
      if (seq === listSeq) void toast({ kind: 'error', message: t('memory.error.load', [errorText(e)]) });
    }
  }

  // 초점 워크스페이스가 바뀌면 다른 저장소의 기억을 가리키지 않게 고른 것을 놓고 목록을 다시 받는다.
  createEffect(
    on(workspaceId, () => {
      setSelected(null);
      void load();
    }),
  );
  // 프로젝트 자리가 사라지면(워크스페이스가 없어지면) 전역으로 돌아간다.
  createEffect(() => {
    if (!workspaceId() && scope() === 'project') setScope('global');
  });

  createEffect(() => {
    const target = selected();
    const wid = workspaceId();
    rev();
    if (!target || !wid) {
      setDoc(null);
      return;
    }
    const seq = ++docSeq;
    readMemory(target.scope, target.name, wid).then(
      (d) => {
        if (seq === docSeq) setDoc(d);
      },
      (e) => {
        if (seq !== docSeq) return;
        setDoc(null);
        void toast({ kind: 'error', message: t('memory.error.read', [errorText(e)]) });
      },
    );
  });

  onMount(() => {
    const offChanged = onEvent('memory.changed', () => void load());
    const offReady = onReady(() => void load());
    onCleanup(() => {
      offChanged();
      offReady();
    });
  });

  function isSelected(sc: MemoryScope, name: string): boolean {
    const cur = selected();
    return cur !== null && cur.scope === sc && cur.name === name;
  }

  async function togglePin(target: { name: string; pinned: boolean }, sc: MemoryScope): Promise<void> {
    const wid = workspaceId();
    if (!wid || busy) return;
    busy = true;
    try {
      await setMemoryPinned(sc, target.name, !target.pinned, wid);
      await load();
    } catch (e) {
      void toast({ kind: 'error', message: t('memory.error.pin', [errorText(e)]) });
    } finally {
      busy = false;
    }
  }

  async function removeEntry(sc: MemoryScope, name: string): Promise<void> {
    const wid = workspaceId();
    if (!wid) return;
    const answer = await confirm({
      title: t('memory.delete.title', { name: titleOf(name) }),
      probe: 'overlay.memdel',
      actions: [
        { id: 'cancel', label: t('memory.delete.cancel') },
        { id: 'delete', label: t('memory.delete.confirm'), primary: true },
      ],
    });
    if (answer !== 'delete') return;
    try {
      await deleteMemory(sc, name, wid);
      const cur = selected();
      if (cur && cur.scope === sc && cur.name === name) setSelected(null);
      await load();
    } catch (e) {
      void toast({ kind: 'error', message: t('memory.error.delete', [errorText(e)]) });
    }
  }

  async function openFolder(): Promise<void> {
    const dir = paths()?.[scope()];
    if (!dir) return;
    try {
      await fsReveal(dir);
    } catch (e) {
      void toast({ kind: 'error', message: t('memory.error.folder', [errorText(e)]) });
    }
  }

  // 전체 화면을 닫고 직전 화면으로 돌아간다(store.closeScreen).
  function close(): void {
    closeScreen();
  }

  return (
    <div class="mem-page" data-probe="memory.root">
      <button
        type="button"
        class="mem-x"
        title={t('memory.close')}
        aria-label={t('memory.close')}
        data-probe="memory.close"
        onClick={close}
      >
        <Icon name="x" size={16} />
      </button>
      <div class="mem-wrap">
        <div class="mem-head" data-probe="memory.head">
          <h2>{t('memory.title')}</h2>
          <span class="mem-sp" />
          <Show when={deviceOf(state.focusPath) === LOCAL}>
            <button
              type="button"
              class="mem-ib"
              title={t('memory.folder')}
              aria-label={t('memory.folder')}
              data-probe="memory.folder"
              disabled={!paths()}
              onClick={() => void openFolder()}
            >
              <Icon name="folder" size={16} />
            </button>
          </Show>
        </div>
        <div class="mem-cols">
          <div class="mem-list" data-probe="memory.list">
            <div data-probe="memory.scope">
              <Segmented options={options()} value={scope()} onChange={setScope} class="mem-scope" />
            </div>
            <div class="mem-rows">
              <Show
                when={shown().length > 0}
                fallback={<p class="mem-empty">{workspaceId() ? t('memory.list.empty') : t('memory.list.noWorkspace')}</p>}
              >
                <For each={shown()}>
                  {(group) => (
                    <div class="mem-group">
                      <div class="mem-gh">
                        {t(`memory.group.${group.key}`)}
                        <span class="n">{group.entries.length}</span>
                      </div>
                      <For each={group.entries}>
                        {(entry) => (
                          <div
                            class="mi2"
                            role="button"
                            tabIndex={0}
                            classList={{ on: isSelected(scope(), entry.name) }}
                            data-probe="memory.list.row"
                            data-selected={isSelected(scope(), entry.name) ? 'true' : 'false'}
                            title={entry.description}
                            onClick={() => setSelected({ scope: scope(), name: entry.name })}
                            onKeyDown={(e) => {
                              if (e.key !== 'Enter' && e.key !== ' ') return;
                              e.preventDefault();
                              setSelected({ scope: scope(), name: entry.name });
                            }}
                          >
                            <span class="t">{titleOf(entry.name)}</span>
                            <span class="acts">
                              <button
                                type="button"
                                class="ab pin"
                                classList={{ on: entry.pinned }}
                                data-probe="memory.list.pin"
                                title={entry.pinned ? t('memory.pin.on') : t('memory.pin.off')}
                                aria-label={entry.pinned ? t('memory.pin.on') : t('memory.pin.off')}
                                onClick={(e) => {
                                  e.stopPropagation();
                                  void togglePin(entry, scope());
                                }}
                              >
                                <Icon name="pin" size={16} />
                              </button>
                              <button
                                type="button"
                                class="ab del"
                                data-probe="memory.list.delete"
                                title={t('memory.delete')}
                                aria-label={t('memory.delete')}
                                onClick={(e) => {
                                  e.stopPropagation();
                                  void removeEntry(scope(), entry.name);
                                }}
                              >
                                <Icon name="trash" size={16} />
                              </button>
                            </span>
                          </div>
                        )}
                      </For>
                    </div>
                  )}
                </For>
              </Show>
            </div>
          </div>
          <article class="mem-doc" data-probe="memory.doc">
            <Show when={doc()} fallback={<p class="mem-empty">{t('memory.doc.empty')}</p>}>
              {(d) => (
                <>
                  <div class="mem-dh">
                    <h1 data-probe="memory.doc.title">{titleOf(d().name)}</h1>
                    <button
                      type="button"
                      class="mem-ib"
                      classList={{ on: d().pinned }}
                      title={d().pinned ? t('memory.pin.on') : t('memory.pin.off')}
                      aria-label={d().pinned ? t('memory.pin.on') : t('memory.pin.off')}
                      data-probe="memory.doc.pin"
                      onClick={() => void togglePin(d(), d().scope)}
                    >
                      <Icon name="pin" size={16} />
                    </button>
                  </div>
                  <p class="mem-lead">{d().description}</p>
                  <MarkdownDoc source={d().body} class="mem-body" />
                </>
              )}
            </Show>
          </article>
        </div>
      </div>
    </div>
  );
}
