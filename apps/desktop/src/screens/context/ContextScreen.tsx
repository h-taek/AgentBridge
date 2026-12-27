// 컨텍스트 화면(spec/02 6.5절, 목업 07). 탭바 없이 가운데 전체를 쓰고, 초점 워크스페이스의 요약·대화·스냅샷을 보여 준다.
// 요약 · 대화 · 스냅샷 전환, '지금 요약', 더 보기의 초기화. context.changed가 오면 다시 받는다.
import { For, Show, createEffect, createMemo, createSignal, onCleanup, untrack } from 'solid-js';
import type { ContextGetResult, Harness } from '@ergane/ui/protocol';
import { CoreError, on, onReady, request } from '../../core/client';
import { unwrapOut } from '../../core/ref';
import { t } from '../../i18n';
import { confirm, openMenu, toast } from '../../overlays';
import { closeScreen, errorText, state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { Icon } from '../../ui/icons';
import { MarkdownDoc } from '../../ui/markdown';
import { formatWhen, irToMarkdown, shownSnapshots, type SummaryLabels } from './model';
import './context.css';

type Pane = 'summary' | 'turns' | 'snapshots';

/** 하니스 점 색. 목업 07의 변수와 같다. */
const HARNESS_COLOR: Record<Harness, string> = { claude: '#d97757', codex: '#5a7bff', agy: '#7d8fd9', opencode: '#ffffff', hermes: '#ffcf33' };

function summaryLabels(): SummaryLabels {
  return {
    decisions: t('context.summary.decisions'),
    pending: t('context.summary.pending'),
    files: t('context.summary.files'),
    commands: t('context.summary.commands'),
    tests: t('context.summary.tests'),
    blockers: t('context.summary.blockers'),
    nextStep: t('context.summary.nextStep'),
    exit: t('context.summary.exit'),
    fileStatus: {
      modified: t('context.file.modified'),
      created: t('context.file.created'),
      deleted: t('context.file.deleted'),
      read: t('context.file.read'),
    },
    testStatus: {
      passed: t('context.test.passed'),
      failed: t('context.test.failed'),
      pending: t('context.test.pending'),
      skipped: t('context.test.skipped'),
    },
  };
}

const firstLine = (text: string) => text.split('\n', 1)[0];

export function ContextScreen() {
  const workspace = () => state.workspaces.find((w) => w.path === state.focusPath) ?? null;
  const workspaceId = () => workspace()?.workspaceId ?? null;
  const [data, setData] = createSignal<ContextGetResult | null>(null);
  const [error, setError] = createSignal<string | null>(null);
  const [pane, setPane] = createSignal<Pane>('summary');
  /** 펼친 대화 턴의 id나 스냅샷 이름. 한 번에 하나다. */
  const [openRow, setOpenRow] = createSignal<string | null>(null);
  const [refining, setRefining] = createSignal(false);
  let seq = 0;

  /** 워크스페이스 id로 받는다. 늦게 온 답은 지금 워크스페이스와 맞을 때만 쓴다. */
  async function load(id: string | null = workspaceId()): Promise<void> {
    if (!id) return;
    const mine = ++seq;
    try {
      const ctx = await request('context.get', { workspaceId: id });
      if (mine !== seq || workspaceId() !== id) return;
      // 요약 속 파일 경로는 그 기기 안의 경로로 보인다.
      setData(unwrapOut(ctx).value);
      setError(null);
    } catch (e) {
      if (mine !== seq || workspaceId() !== id) return;
      setError(errorText(e));
    }
  }

  // 워크스페이스가 바뀌면 앞 내용을 지우고 새로 받는다(id가 아직 없으면 받을 때까지 기다린다).
  // 펼침은 여기서 지우지 않는다: 새 워크스페이스를 여는 요청은 id가 오기 전에 펼침을 정하고, 여기서 지우면 그것이 사라진다.
  createEffect(() => {
    const id = workspaceId();
    untrack(() => {
      setData(null);
      setError(null);
      void load(id);
    });
  });

  // 문서를 열라는 요청(검색 창·명령)이 오면 그 전환과 펼침을 맞춘다.
  createEffect(() => {
    const target = state.contextTarget;
    untrack(() => {
      if (!target || target.kind === 'summary') {
        setPane('summary');
        setOpenRow(null);
      } else if (target.kind === 'turns') {
        setPane('turns');
        setOpenRow(target.turnId ?? null);
      } else {
        setPane('snapshots');
        setOpenRow(target.name);
      }
    });
  });

  const offChanged = on('context.changed', (p) => {
    if (p.workspaceId === workspaceId()) void load();
  });
  const offReady = onReady(() => void load());
  onCleanup(() => {
    offChanged();
    offReady();
  });

  const turns = () => data()?.turns ?? [];
  const snapshots = createMemo(() => {
    const d = data();
    const target = state.contextTarget;
    return d ? shownSnapshots(d, target?.kind === 'snapshot' ? target.name : undefined) : [];
  });
  const summaryMarkdown = createMemo(() => {
    const ir = data()?.ir;
    return ir ? irToMarkdown(ir, summaryLabels()) : '';
  });
  /** 열라고 받은 스냅샷이 없다(지워졌다). 최신이라 요약으로도 보이는 스냅샷은 목록에 되살려 열린다. */
  const snapshotMissing = () => {
    const target = state.contextTarget;
    return target?.kind === 'snapshot' && data() !== null && !snapshots().some((s) => s.name === target.name);
  };

  const meta = () => {
    const d = data();
    if (!d) return '';
    const head = d.ir
      ? t('context.meta.summary', [formatWhen(d.ir.meta.updatedAt), d.ir.meta.lastModel])
      : t('context.meta.none');
    return `${head} · ${t('context.meta.turns', [d.turns.length])}`;
  };

  /** '지금 요약'. 시한을 넘긴 것은 실패로 보지 않는다(core가 계속하고, 끝나면 context.changed가 다시 그린다). */
  async function refine(): Promise<void> {
    const id = workspaceId();
    if (!id || refining()) return;
    setRefining(true);
    const started = Date.now();
    let timedOut = false;
    try {
      const result = await request('context.refine', { workspaceId: id });
      if (result.outcome === 'success') {
        void toast({ kind: 'info', message: t('context.refine.done', [Date.now() - started]) });
      } else if (result.outcome === 'off') {
        void toast({ kind: 'info', message: t('context.refine.off') });
      }
    } catch (e) {
      if (e instanceof CoreError && e.kind === 'timeout') timedOut = true;
      else void toast({ kind: 'error', message: t('context.refine.failed', [errorText(e)]) });
    } finally {
      setRefining(false);
      if (!timedOut) await load(id);
    }
  }

  /** 더 보기 → 컨텍스트 초기화. 확인 창을 거쳐 이 워크스페이스의 요약·대화·스냅샷을 모두 비운다(장기 메모리는 건드리지 않는다). */
  async function reset(anchor: DOMRect): Promise<void> {
    const id = workspaceId();
    if (!id) return;
    const picked = await openMenu(anchor, [{ id: 'reset', label: t('context.menu.reset') }], { align: 'right', minWidth: 240, probe: 'overlay.ctxmore' });
    if (picked !== 'reset') return;
    const answer = await confirm({
      title: t('context.reset.title'),
      actions: [
        { id: 'cancel', label: t('context.reset.cancel') },
        { id: 'reset', label: t('context.reset.confirm'), primary: true },
      ],
    });
    if (answer !== 'reset') return;
    try {
      await request('context.reset', { workspaceId: id });
    } catch (e) {
      if (e instanceof CoreError && e.kind === 'busy') void toast({ kind: 'warn', message: t('context.reset.busy') });
      else void toast({ kind: 'error', message: t('context.reset.failed', [errorText(e)]) });
      return;
    }
    void toast({ kind: 'info', message: t('context.reset.done') });
    await load(id);
  }

  const toggleRow = (id: string) => setOpenRow(openRow() === id ? null : id);

  return (
    <div class="ctx" data-probe="context.root">
      <div class="ctx-page">
        <button type="button" class="ctx-close" title={t('context.close')} onClick={() => closeScreen()} data-probe="context.close">
          <Icon name="x" />
        </button>
        <div class="ctx-wrap">
          <div class="ctx-head">
            <div>
              <h2 data-probe="context.head.title">{workspace()?.title ?? ''}</h2>
              <div class="ctx-meta" data-probe="context.head.meta">{meta()}</div>
            </div>
            <span class="ctx-sp" />
            <button
              type="button"
              class="ctx-ib"
              title={refining() ? t('context.refine.busy') : t('context.refine')}
              disabled={!workspaceId() || refining()}
              onClick={() => void refine()}
              data-probe="context.head.refine"
            >
              <Icon name="spark" />
            </button>
            <button
              type="button"
              class="ctx-ib"
              title={t('context.more')}
              disabled={!workspaceId()}
              onClick={(e) => void reset(e.currentTarget.getBoundingClientRect())}
              data-probe="context.head.more"
            >
              <Icon name="more" />
            </button>
          </div>

          <div class="ctx-seg" data-probe="context.seg">
            <span
              classList={{ on: pane() === 'summary' }}
              onClick={() => setPane('summary')}
              data-probe={pane() === 'summary' ? 'context.seg.on' : 'context.seg.summary'}
            >
              {t('context.tab.summary')}
            </span>
            <span
              classList={{ on: pane() === 'turns' }}
              onClick={() => setPane('turns')}
              data-probe={pane() === 'turns' ? 'context.seg.on' : 'context.seg.turns'}
            >
              {t('context.tab.turns')} <em>{turns().length}</em>
            </span>
            <span
              classList={{ on: pane() === 'snapshots' }}
              onClick={() => setPane('snapshots')}
              data-probe={pane() === 'snapshots' ? 'context.seg.on' : 'context.seg.snapshots'}
            >
              {t('context.tab.snapshots')} <em>{snapshots().length}</em>
            </span>
          </div>

          <Show
            when={data()}
            fallback={<p class="ctx-empty" data-probe="context.empty">{error() ? t('context.load.failed', [error()!]) : t('context.loading')}</p>}
          >
            <Show when={pane() === 'summary'}>
              <Show when={data()?.ir} fallback={<p class="ctx-empty" data-probe="context.empty">{t('context.summary.none')}</p>}>
                <div data-probe="context.doc">
                  <MarkdownDoc source={summaryMarkdown()} class="ctx-doc" />
                </div>
              </Show>
            </Show>

            <Show when={pane() === 'turns'}>
              <For each={turns()} fallback={<p class="ctx-empty" data-probe="context.empty">{t('context.turns.empty')}</p>}>
                {(turn) => (
                  <div class="ctx-row" classList={{ open: openRow() === turn.id }}>
                    <div class="ctx-line" onClick={() => toggleRow(turn.id)} data-probe="context.list.row">
                      <Chevron dir={openRow() === turn.id ? 'down' : 'right'} kind="toggle" />
                      <span class="ctx-title">{firstLine(turn.user)}</span>
                      <i class="ctx-dot" style={{ background: HARNESS_COLOR[turn.model] ?? 'var(--fg)' }} />
                      <span class="ctx-when">{formatWhen(turn.completedAt)}</span>
                    </div>
                    <Show when={openRow() === turn.id}>
                      <div class="ctx-detail" data-probe="context.list.detail">
                        <p class="ctx-user">{turn.user}</p>
                        <p class="ctx-answer">{turn.assistantBody || t('context.turn.noAnswer')}</p>
                        <For each={turn.toolCalls}>{(c) => <p class="ctx-tool">{c.tool} {c.arg}</p>}</For>
                      </div>
                    </Show>
                  </div>
                )}
              </For>
            </Show>

            <Show when={pane() === 'snapshots'}>
              <Show when={snapshotMissing()}>
                <p class="ctx-empty">{t('context.snapshots.notFound')}</p>
              </Show>
              <For each={snapshots()} fallback={<p class="ctx-empty" data-probe="context.empty">{t('context.snapshots.empty')}</p>}>
                {(snap) => (
                  <div class="ctx-row" classList={{ open: openRow() === snap.name }}>
                    <div class="ctx-line" onClick={() => toggleRow(snap.name)} data-probe="context.list.row">
                      <Chevron dir={openRow() === snap.name ? 'down' : 'right'} kind="toggle" />
                      <span class="ctx-title">{snap.ir.intent.goal || t('context.snapshot.noGoal')}</span>
                      <span class="ctx-when">{formatWhen(snap.archivedAt)}</span>
                    </div>
                    <Show when={openRow() === snap.name}>
                      <div class="ctx-detail ctx-snap" data-probe="context.list.detail">
                        <MarkdownDoc source={irToMarkdown(snap.ir, summaryLabels())} class="ctx-doc" />
                        <p class="ctx-tool">{t('context.snapshot.turns', [snap.turnCount])}</p>
                      </div>
                    </Show>
                  </div>
                )}
              </For>
            </Show>
          </Show>
        </div>
      </div>
    </div>
  );
}
