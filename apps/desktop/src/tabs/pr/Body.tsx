// PR 탭 몸체(spec/02 6.7절 •3, 목업 06 .prp · 목업 11 review).
// 읽는 때: 탭을 열 때 · 탭을 다시 고를 때 · 창 초점이 돌아올 때 · 내 조작(댓글·리뷰·병합) 직후. 폴링은 없다.
// 제목 · 상태 · 합칠 브랜치, 본문, 검사 결과, 댓글(리뷰·코드 줄 댓글 포함)과 댓글 칸, 오른쪽에 리뷰어 · 라벨 · 바뀐 파일과
// Checkout · Review · Merge Pull Request. 리뷰어가 본인이면 Review는 Comment만 쓴다.
// 탭을 연 저장소(`data.repo`)를 모든 읽기·쓰기에 실어, 그 사이 폴더의 origin이 바뀌어도 다른 저장소의 같은 번호 PR에는 쓰지 않는다.
import { For, Match, Show, Switch, createEffect, createSignal, on, onCleanup, onMount } from 'solid-js';
import { t, language } from '../../i18n';
import { confirm, openPopover, toast } from '../../overlays';
import { findTab } from '../../state/actions';
import { errorText, setTabData, state } from '../../state/store';
import type { Tab } from '../../state/model';
import { MarkdownDoc } from '../../ui/markdown';
import { Icon } from '../../ui/icons';
import { checkoutPr, type PrTabData } from '../../panels/github/actions';
import {
  githubMergeMethod,
  githubPrComment,
  githubPrDetail,
  githubPrMerge,
  githubPrReview,
  repoKey,
  type PrDetail,
  type ReviewKind,
  type TimelineEntry,
} from '../../panels/github/api';
import { guideOf, type Guide } from '../../panels/github/guide';
import { PrIcon } from '../../panels/github/icons';
import { ago } from './ago';
import { mergeBlock } from './merge';
import '../../ui/ui.css';
import './pr.css';

type Load =
  | { kind: 'loading' }
  | { kind: 'ready'; d: PrDetail }
  | { kind: 'error'; guide: Guide };


function ReviewForm(props: { own: boolean; close: () => void; send: (kind: ReviewKind, body: string) => Promise<boolean> }) {
  const [text, setText] = createSignal('');
  const [busy, setBusy] = createSignal(false);
  const submit = async (kind: ReviewKind) => {
    if (busy()) return;
    setBusy(true);
    const ok = await props.send(kind, text());
    setBusy(false);
    if (ok) props.close();
  };
  const empty = () => text().trim() === '';
  return (
    <div class="pr-review" data-probe="pr.review">
      <textarea
        ref={(el) => queueMicrotask(() => el.focus())}
        placeholder={t('pr.review.placeholder')}
        value={text()}
        data-probe="pr.review.input"
        onInput={(e) => setText(e.currentTarget.value)}
      />
      <div class="bt">
        <button type="button" class="btn2" data-probe="pr.review.comment" disabled={busy() || empty()} onClick={() => void submit('comment')}>
          {t('pr.review.comment')}
        </button>
        <span class="sp" />
        <button
          type="button"
          class="btn2"
          data-probe="pr.review.requestChanges"
          title={props.own ? t('pr.review.own') : undefined}
          disabled={busy() || props.own || empty()}
          onClick={() => void submit('request-changes')}
        >
          {t('pr.review.requestChanges')}
        </button>
        <button
          type="button"
          class="btn2 pri"
          data-probe="pr.review.approve"
          title={props.own ? t('pr.review.own') : undefined}
          disabled={busy() || props.own}
          onClick={() => void submit('approve')}
        >
          {t('pr.review.approve')}
        </button>
      </div>
    </div>
  );
}

function EntryBox(props: { e: TimelineEntry; now: number }) {
  const where = () => {
    if (props.e.kind !== 'inline' || !props.e.path) return '';
    return props.e.line ? t('pr.inline.line', [props.e.path, props.e.line]) : props.e.path;
  };
  const when = () => [ago(props.e.createdAt, props.now, language()), where()].filter(Boolean).join(' · ');
  return (
    <div class="box" data-probe="pr.entry" data-kind={props.e.kind}>
      <div class="bh">
        <b>{props.e.author}</b>
        <Show when={props.e.kind === 'review' && props.e.state}>{(s) => <span class="pill">{t(`pr.reviewer.${s()}`)}</span>}</Show>
        <span class="dim">{when()}</span>
      </div>
      <Show when={props.e.body.trim()}>
        <div class="bb">
          <MarkdownDoc source={props.e.body} />
        </div>
      </Show>
    </div>
  );
}

export function PrBody(props: { tab: Tab & { data: PrTabData }; visible: boolean; focused: boolean }) {
  const cwd = () => props.tab.data.cwd;
  const number = () => props.tab.data.number;
  const repo = () => props.tab.data.repo;
  const workspacePath = () => findTab(state, props.tab.id)?.path ?? cwd();
  const [load, setLoad] = createSignal<Load>({ kind: 'loading' });
  const [busy, setBusy] = createSignal(false);
  const [reply, setReply] = createSignal('');
  /** 상대 시각의 기준. 읽을 때마다 새로 잡는다. */
  const [now, setNow] = createSignal(Date.now());
  let seq = 0;
  let reviewBtn: HTMLButtonElement | undefined;
  /** 열려 있는 Review 팝오버를 닫는 함수. 팝오버는 공용 호스트에 있어 탭이 사라져도 남으므로 탭이 직접 닫는다. */
  let closeReview: (() => void) | null = null;
  let gone = false;
  const dropReview = () => {
    const c = closeReview;
    closeReview = null;
    c?.();
  };

  const reload = async () => {
    const mine = ++seq;
    try {
      const d = await githubPrDetail(cwd(), number(), repo());
      if (mine !== seq) return;
      setNow(Date.now());
      setLoad({ kind: 'ready', d });
      // 탭 제목은 PR 제목을 따른다(탭을 되살려도 보이게 데이터에 둔다). 저장소를 모르던 탭은 처음 읽은 저장소로 고정한다.
      const pinned = repo() ?? repoKey(d.repo);
      if (props.tab.data.title !== d.title || repo() !== pinned) setTabData(props.tab.id, { ...props.tab.data, repo: pinned, title: d.title });
    } catch (e) {
      if (mine !== seq) return;
      const guide = guideOf(e);
      const cur = load();
      // 이미 읽은 내용이 있으면 일시 오류로 지우지 않고 알린다. 안내가 필요한 오류(로그인 · gh 없음)는 화면을 대신한다.
      if (cur.kind === 'ready' && guide.kind === 'error') void toast({ kind: 'error', message: guide.message });
      else setLoad({ kind: 'error', guide });
    }
  };

  const onFocus = () => {
    if (props.visible) void reload();
  };
  onMount(() => {
    void reload();
    window.addEventListener('focus', onFocus);
  });
  onCleanup(() => {
    window.removeEventListener('focus', onFocus);
    gone = true;
    dropReview();
  });
  createEffect(
    on(
      () => props.visible,
      (v, prev) => {
        if (v && prev === false) void reload();
        // 다른 탭으로 옮기면 이 탭의 Review 입력도 닫는다(다른 탭 위에 남아 이 PR로 보내지 않게).
        if (!v) dropReview();
      },
    ),
  );

  /** 쓰기 동작 하나를 감싼다: 도는 동안 단추를 끄고, 끝나면 다시 읽는다. 실패하면 알린다. */
  const act = async (fn: () => Promise<void>): Promise<boolean> => {
    if (busy()) return false;
    setBusy(true);
    try {
      await fn();
      await reload();
      return true;
    } catch (e) {
      void toast({ kind: 'error', message: errorText(e) });
      return false;
    } finally {
      setBusy(false);
    }
  };

  const sendReply = async () => {
    const body = reply().trim();
    if (!body) return;
    const [c, n, r] = [cwd(), number(), repo()];
    if (await act(() => githubPrComment(c, n, body, r))) setReply('');
  };

  const openReview = (d: PrDetail) => {
    if (!reviewBtn) return;
    // Review 단추 아래, 단추 오른쪽 끝에 창의 오른쪽 끝을 맞춘다(목업 11 · review).
    const anchor = reviewBtn.getBoundingClientRect();
    const [c, n, pin] = [cwd(), number(), repo()];
    dropReview();
    let close: () => void = () => undefined;
    close = openPopover(anchor, () => (
      <ReviewForm
        own={d.author === d.viewer}
        close={() => dropReview()}
        // 탭이 사라졌거나 가려진 뒤에는 보내지 않는다.
        send={(kind, body) =>
          gone || !props.visible
            ? Promise.resolve(false)
            : act(async () => {
                await githubPrReview(c, n, kind, body, pin);
                void toast({ kind: 'info', message: t('pr.review.sent') });
              })
        }
      />
    ), { frame: 'plain', align: 'right', probe: 'overlay.review' });
    closeReview = () => close();
  };

  const merge = async (d: PrDetail) => {
    if (busy()) return;
    // 사용자가 보고 있는 커밋. 확인 창이 떠 있는 동안 새 커밋이 올라오면 병합이 거절된다.
    const sha = d.headSha;
    const [c, n, r] = [cwd(), number(), repo()];
    let method;
    try {
      method = await githubMergeMethod(c, r);
    } catch (e) {
      void toast({ kind: 'error', message: errorText(e) });
      return;
    }
    const pick = await confirm({
      title: t('pr.merge.title', [n]),
      body: t('pr.merge.body', [t(`pr.method.${method}`)]),
      actions: [
        { id: 'cancel', label: t('shell.common.cancel') },
        { id: 'merge', label: t('pr.btn.merge'), primary: true },
      ],
    });
    if (pick !== 'merge') return;
    const ok = await act(() => githubPrMerge(c, n, method, sha, r));
    if (ok) void toast({ kind: 'info', message: t('pr.merge.done', [n]) });
  };

  return (
    <div class="prtab" data-probe="pr.tab">
      <Switch>
        <Match when={load().kind === 'ready' && (load() as { d: PrDetail }).d}>
          {(d) => {
            const block = () => mergeBlock(d());
            const own = () => d().author === d().viewer;
            const status = () => (d().state === 'open' && d().draft ? 'draft' : d().state);
            return (
              <div class="prw">
                <div class="prh">
                  <h1 data-probe="pr.title">
                    {d().title} <span class="num">#{d().number}</span>
                  </h1>
                  <div class="prm" data-probe="pr.meta">
                    <span class="st-open" data-probe="pr.status" data-state={status()}>
                      <PrIcon size={13} />
                      {t(`pr.status.${status()}`)}
                    </span>
                    <b>{d().author}</b>
                    <code data-probe="pr.head">{d().head}</code>→<code data-probe="pr.base">{d().base}</code>
                    <span class="dim">{d().commits === 1 ? t('pr.commits.one') : t('pr.commits.other', [d().commits])}</span>
                  </div>
                </div>
                <div class="prc">
                  <div class="prmain">
                    <div class="box" data-probe="pr.body">
                      <div class="bh">
                        <b>{d().author}</b>
                        <span class="dim">{ago(d().createdAt, now(), language())}</span>
                      </div>
                      <div class="bb" classList={{ empty: !d().body.trim() }}>
                        <Show when={d().body.trim()} fallback={t('pr.body.empty')}>
                          <MarkdownDoc source={d().body} />
                        </Show>
                      </div>
                    </div>
                    <Show when={d().checks !== 'none'}>
                      <div class={`tlx ${d().checks}`} data-probe="pr.checks" data-state={d().checks}>
                        <Icon name={d().checks === 'passed' ? 'check' : 'alert'} size={15} />
                        <span>
                          <b>{t(`pr.checks.${d().checks}`)}</b>
                          <Show when={d().checkItems.length > 0}> · {d().checkItems.map((c) => c.name).join(' · ')}</Show>
                        </span>
                      </div>
                    </Show>
                    <For each={d().timeline}>{(e) => <EntryBox e={e} now={now()} />}</For>
                    <div class="box reply" data-probe="pr.reply">
                      <textarea
                        placeholder={t('pr.comment.placeholder')}
                        value={reply()}
                        data-probe="pr.reply.input"
                        onInput={(e) => setReply(e.currentTarget.value)}
                      />
                      <div class="rf">
                        <button type="button" class="btn" data-probe="pr.reply.send" disabled={busy() || !reply().trim()} onClick={() => void sendReply()}>
                          {t('pr.comment.send')}
                        </button>
                      </div>
                    </div>
                  </div>
                  <div class="prside">
                    <div class="sd" data-probe="pr.side.reviewers">
                      <h4>{t('pr.side.reviewers')}</h4>
                      <For each={d().reviewers}>
                        {(r) => (
                          <div>
                            {r.name} <span class="dim">· {t(`pr.reviewer.${r.state}`)}</span>
                          </div>
                        )}
                      </For>
                    </div>
                    <div class="sd" data-probe="pr.side.labels">
                      <h4>{t('pr.side.labels')}</h4>
                      <For each={d().labels}>{(l) => <span class="lb">{l.name}</span>}</For>
                    </div>
                    <div class="sd" data-probe="pr.side.files">
                      <h4>{t('pr.side.files')}</h4>
                      <div class="dim">
                        {d().changedFiles} · +{d().additions} −{d().deletions}
                      </div>
                    </div>
                    <div class="sbtns" data-probe="pr.buttons">
                      <button
                        type="button"
                        class="btn"
                        data-probe="pr.btn.checkout"
                        disabled={busy()}
                        onClick={() => void act(async () => void (await checkoutPr(workspacePath(), cwd(), number(), repo())))}
                      >
                        {t('pr.btn.checkout')}
                      </button>
                      <button
                        type="button"
                        class="btn"
                        ref={reviewBtn}
                        data-probe="pr.btn.review"
                        data-own={own()}
                        disabled={busy()}
                        onClick={() => openReview(d())}
                      >
                        {t('pr.btn.review')}
                      </button>
                      <button
                        type="button"
                        class="btn"
                        data-probe="pr.btn.merge"
                        disabled={busy() || block() !== null}
                        title={block() ? t(`pr.${block()}`) : undefined}
                        onClick={() => void merge(d())}
                      >
                        {t('pr.btn.merge')}
                      </button>
                      <Show when={block()}>{(k) => <div class="why" data-probe="pr.merge.reason">{t(`pr.${k()}`)}</div>}</Show>
                    </div>
                  </div>
                </div>
              </div>
            );
          }}
        </Match>
        <Match when={load().kind === 'error' && (load() as { guide: Guide }).guide}>
          {(g) => (
            <div class="msg" data-probe="pr.guide" data-kind={g().kind}>
              <div>{g().message}</div>
              <Show when={g().kind === 'login'}>
                <div>{t('github.guide.loginHint')}</div>
                <code>{t('github.guide.loginCmd')}</code>
              </Show>
              <Show when={g().kind === 'error'}>
                <div>
                  <button type="button" class="btn" data-probe="pr.retry" onClick={() => void reload()}>
                    {t('pr.retry')}
                  </button>
                </div>
              </Show>
            </div>
          )}
        </Match>
        <Match when={true}>
          <div class="msg" data-probe="pr.loading">{t('pr.loading')}</div>
        </Match>
      </Switch>
    </div>
  );
}
