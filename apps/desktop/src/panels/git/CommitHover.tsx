// 그래프 커밋 줄에 마우스를 올리면 뜨는 커밋 카드(VS Code 그래프 호버): 작성자·시각, 메시지 전체, 변경 규모, 해시 복사와
// GitHub에서 열기. 줄 위에 0.5초 머물면 정보를 읽어 띄우고, 줄과 카드 밖으로 나가면 닫는다.
import { For, Show, createSignal } from 'solid-js';
import { language, t } from '../../i18n';
import { openPopover } from '../../overlays';
import { openBrowserTab } from '../../tabs/browser/open';
import { Icon } from '../../ui/icons';
import { gitCommitDetail, githubCommitAvatar, type Commit, type CommitDetail } from './api';
import { BranchIcon } from './icons';

const HOVER_MS = 500;
const LEAVE_MS = 200;

/** '1시간 전'과 '(2026년 12월 18일 오후 9:00)'. */
export function commitTime(iso: string, now: number, lang: string): { ago: string; at: string } {
  const when = new Date(iso).getTime();
  const sec = Math.round((when - now) / 1000);
  const rtf = new Intl.RelativeTimeFormat(lang, { numeric: 'auto' });
  const steps: [Intl.RelativeTimeFormatUnit, number][] = [
    ['year', 31_536_000],
    ['month', 2_592_000],
    ['day', 86_400],
    ['hour', 3_600],
    ['minute', 60],
  ];
  const [unit, size] = steps.find(([, s]) => Math.abs(sec) >= s) ?? ['second', 1];
  return {
    ago: rtf.format(Math.round(sec / size), unit),
    at: new Intl.DateTimeFormat(lang, { dateStyle: 'long', timeStyle: 'short' }).format(when),
  };
}

function Card(props: {
  commit: Commit;
  detail: CommitDetail;
  avatar: Promise<string | null>;
  workspacePath: string;
  enter: () => void;
  leave: () => void;
  close: () => void;
}) {
  // 프로필 사진은 GitHub에 물어 늦게 올 수 있다. 오기 전·없을 때는 사람 아이콘이다.
  const [avatar, setAvatar] = createSignal<string | null>(null);
  void props.avatar.then(setAvatar);
  const time = () => commitTime(props.detail.date, Date.now(), language());
  const paragraphs = () => props.detail.message.split(/\n\s*\n/).map((p) => p.trim()).filter(Boolean);
  const copy = () => void navigator.clipboard.writeText(props.commit.sha).catch(() => undefined);
  return (
    <div class="ghover" data-probe="git.graph.hover" onMouseEnter={() => props.enter()} onMouseLeave={() => props.leave()}>
      <div class="gh-who">
        <Show when={avatar()} fallback={<Icon name="user" size={14} />}>
          {(src) => <img class="gh-av" src={src()} alt="" />}
        </Show>
        <b>{props.detail.author}</b>
        <span class="gh-dim gh-comma">,</span>
        <Icon name="clock" size={12} />
        <span class="gh-when">
          {time().ago} ({time().at})
        </span>
      </div>
      <div class="gh-msg">
        <For each={paragraphs()}>{(p) => <p>{p}</p>}</For>
      </div>
      <div class="gh-sep" />
      <div class="gh-stat" data-probe="git.graph.hover.stat">
        {t('git.hover.files', [props.detail.files])}
        <Show when={props.detail.insertions > 0}>
          {', '}
          <span class="gh-add">{t('git.hover.insertions', [props.detail.insertions])}</span>
        </Show>
        <Show when={props.detail.deletions > 0}>
          {', '}
          <span class="gh-del">{t('git.hover.deletions', [props.detail.deletions])}</span>
        </Show>
      </div>
      <div class="gh-foot">
        <BranchIcon />
        <button type="button" class="gh-link" title={t('git.hover.copy')} data-probe="git.graph.hover.copy" onClick={copy}>
          {props.commit.shortSha}
        </button>
        <button type="button" class="gh-ib" title={t('git.hover.copy')} onClick={copy}>
          <Icon name="copy" size={12} />
        </button>
        <Show when={props.detail.webUrl}>
          {(url) => (
            <>
              <span class="gh-dim">|</span>
              <button
                type="button"
                class="gh-link"
                data-probe="git.graph.hover.github"
                onClick={() => {
                  props.close();
                  openBrowserTab(props.workspacePath, url());
                }}
              >
                {t('git.hover.github')}
              </button>
            </>
          )}
        </Show>
      </div>
    </div>
  );
}

/** 그래프 하나에 붙는 호버 조종기. 줄의 mouseenter·mouseleave를 넘겨받는다. 줄의 `closest('.gitv')`로 패널 자리를 잰다. */
export function commitHover(handle: () => { cwd: string; workspacePath: string }) {
  const cache = new Map<string, Promise<CommitDetail | null>>();
  const avatars = new Map<string, Promise<string | null>>();
  const avatarOf = (sha: string) => {
    let p = avatars.get(sha);
    if (!p) {
      p = githubCommitAvatar(handle().cwd, sha).catch(() => null);
      avatars.set(sha, p);
    }
    return p;
  };
  let wait: ReturnType<typeof setTimeout> | undefined;
  let leaving: ReturnType<typeof setTimeout> | undefined;
  let shown: { sha: string; close: () => void } | null = null;
  const detail = (sha: string) => {
    let p = cache.get(sha);
    if (!p) {
      p = gitCommitDetail(handle().cwd, sha).catch(() => null);
      cache.set(sha, p);
    }
    return p;
  };
  const hide = () => {
    clearTimeout(leaving);
    shown?.close();
    shown = null;
  };
  const leave = () => {
    clearTimeout(wait);
    clearTimeout(leaving);
    leaving = setTimeout(hide, LEAVE_MS);
  };
  const enter = (el: HTMLElement, commit: Commit) => {
    clearTimeout(leaving);
    clearTimeout(wait);
    if (shown?.sha === commit.sha) return;
    wait = setTimeout(async () => {
      const avatar = avatarOf(commit.sha);
      const d = await detail(commit.sha);
      if (!d || !el.isConnected || !el.matches(':hover')) return;
      hide();
      // 그래프를 가리지 않게 Git 패널 왼쪽 바깥에, 마우스가 올라간 줄 높이에서 연다(카드 오른쪽 끝이 패널 왼쪽 6px 앞).
      const row = el.getBoundingClientRect();
      const panel = el.closest('.gitv')?.getBoundingClientRect() ?? row;
      const close = openPopover(
        new DOMRect(panel.left - 6, row.top - 4, 0, 0),
        () => <Card commit={commit} detail={d} avatar={avatar} workspacePath={handle().workspacePath} enter={() => clearTimeout(leaving)} leave={leave} close={hide} />,
        { frame: 'plain', align: 'right', probe: 'git.graph.hover.pop' },
      );
      shown = { sha: commit.sha, close };
    }, HOVER_MS);
  };
  return { enter, leave, dispose: hide };
}
