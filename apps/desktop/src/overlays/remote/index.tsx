// SSH 원격 연결 창(spec/02 6.12절, 목업 11 '원격 연결'): 호스트 고르기 · 호스트 추가 · 원격 폴더 고르기, 그리고 `ssh`가 묻는 비밀번호 · 키 암호 ·
// 처음 보는 호스트 키. 물음 창은 어느 화면에서든 물음이 오면 맨 위에 뜬다.
import { For, Match, Show, Switch, createComputed, createEffect, createMemo, createSignal, on, onCleanup, untrack } from 'solid-js';
import { path as paths } from '@ergane/ui/platform';
import { connOf } from '../../core/client';
import { addConfigHost, answerQuestion, configHosts, connectHost, hostState, online, onHostState, questions, savedHosts, type Question } from '../../core/devices';
import { homeOf } from '../../core/home';
import { refOf, type Device } from '../../core/ref';
import { t } from '../../i18n';
import { AppError } from '../../invoke';
import { fsDrives, fsList } from '../../panels/files/api';
import { errorText } from '../../state/store';
import { Icon } from '../../ui/icons';
import { createFloat } from '../float';
import { Dialog } from './Dialog';
import { parentDir, splitTyped } from '../../panels/files/typedPath';
import { fingerprint, foldersShown } from './model';
import './remote.css';

type Step = { at: 'hosts'; wait?: Device } | { at: 'add' } | { at: 'folder'; host: Device };
interface Flow {
  step: Step;
  done: (path: string | null) => void;
}

const [flow, setFlow] = createSignal<Flow | null>(null);

/** 호스트와 그 기기의 폴더를 고르게 한다. 고른 폴더(기기를 붙인 경로), 그만두면 null. 그만둬도 붙은 호스트는 남는다. */
export function pickRemoteFolder(): Promise<string | null> {
  mountRemoteDialogs();
  flow()?.done(null);
  place!();
  return new Promise((resolve) => {
    const done = (path: string | null) => {
      setFlow(null);
      resolve(path);
    };
    setFlow({ step: { at: 'hosts' }, done });
  });
}

const go = (step: Step) => setFlow((f) => f && { ...f, step });

let place: (() => void) | null = null;
/** 물음 창이 언제든 뜨도록 앱이 뜰 때 한 번 붙인다. */
export function mountRemoteDialogs(): void {
  place ??= createFloat(() => <RemoteDialogs />);
}

function RemoteDialogs() {
  const step = <A extends Step['at']>(at: A) => {
    const s = flow()?.step;
    return s?.at === at ? (s as Extract<Step, { at: A }>) : null;
  };
  // 물음은 연결 창이 떠 있지 않을 때 초점이 있는 창에 띄운다.
  createComputed(
    on(
      () => questions()[0] !== undefined,
      (asking) => asking && untrack(flow) === null && place?.(),
    ),
  );
  // 기다리던 호스트가 붙으면 폴더 고르기로 간다. 실패하면 고르기로 돌아간다(이유는 알림이 보인다).
  onCleanup(
    onHostState((s) => {
      const f = flow();
      if (f?.step.at !== 'hosts' || f.step.wait !== s.host) return;
      if (s.state === 'ready') go({ at: 'folder', host: s.host });
      else if (s.state === 'offline') go({ at: 'hosts' });
    }),
  );
  return (
    <Show
      when={questions()[0]}
      keyed
      fallback={
        <Switch>
          <Match when={step('hosts')}>{(s) => <HostPicker wait={s().wait} />}</Match>
          <Match when={step('add')}>
            <AddHost />
          </Match>
          <Match when={step('folder')}>{(s) => <FolderPicker host={s().host} />}</Match>
        </Switch>
      }
    >
      {(q) => <Asking q={q} />}
    </Show>
  );
}

const close = () => flow()?.done(null);

async function choose(host: Device): Promise<void> {
  if (online(host)) return void go({ at: 'folder', host });
  go({ at: 'hosts', wait: host });
  await connectHost(host).catch(() => go({ at: 'hosts' }));
}

/** 고르기 목록의 짚은 줄과 화살표 키. */
function createList(count: () => number) {
  const [hi, setHi] = createSignal(0);
  createEffect(on(count, (n) => setHi((i) => Math.min(i, Math.max(0, n - 1))), { defer: true }));
  const onKey = (e: KeyboardEvent) => {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    if (count()) setHi((i) => (i + (e.key === 'ArrowDown' ? 1 : count() - 1)) % count());
  };
  return { hi, setHi, onKey };
}

function HostPicker(props: { wait?: Device }) {
  const [all, setAll] = createSignal<string[] | null>(null);
  const [query, setQuery] = createSignal('');
  void configHosts().then(setAll, () => setAll([]));
  const shown = createMemo(() => (all() ?? []).filter((h) => h.toLowerCase().includes(query().trim().toLowerCase())));
  const list = createList(() => shown().length);
  const status = (h: string): string => {
    if (props.wait === h || hostState(h)?.state === 'connecting') return t('remote.connecting');
    if (online(h)) return t('remote.online');
    return savedHosts().some((s) => s.name === h) ? t('remote.offline') : '';
  };
  return (
    <Dialog title={t('remote.hosts.title')} probe="overlay.remote-hosts" onClose={close} onSubmit={() => shown()[list.hi()] && void choose(shown()[list.hi()])}>
      <input class="ovfield" placeholder={t('remote.hosts.find')} spellcheck={false} value={query()} onInput={(e) => setQuery(e.currentTarget.value)} onKeyDown={list.onKey} />
      <div class="pick-list">
        <For each={shown()}>
          {(h, i) => (
            <div class="it" classList={{ hi: list.hi() === i() }} data-probe="overlay.remote-host" onMouseEnter={() => list.setHi(i())} onClick={() => void choose(h)}>
              <Icon name="host" size={15} />
              <span class="lb">{h}</span>
              <span class="k">{status(h)}</span>
            </div>
          )}
        </For>
        <Show when={all()?.length === 0}>
          <p>{t('remote.hosts.none')}</p>
        </Show>
      </div>
      <div class="bt">
        <button type="button" class="btn2" onClick={() => go({ at: 'add' })}>
          {t('remote.hosts.add')}
        </button>
        <span class="sp" />
        <button type="button" class="btn2" onClick={close}>
          {t('shell.common.cancel')}
        </button>
      </div>
    </Dialog>
  );
}

const FIELDS = ['name', 'address', 'port', 'key'] as const;
type Field = (typeof FIELDS)[number];

function AddHost() {
  const [form, setForm] = createSignal<Record<Field, string>>({ name: '', address: '', port: '22', key: '' });
  const [error, setError] = createSignal<{ field?: string; text: string } | null>(null);
  const submit = async () => {
    const f = form();
    const port = Number(f.port.trim() || 22);
    if (!Number.isInteger(port) || port < 1 || port > 65535) return void setError({ field: 'port', text: t('remote.add.badPort') });
    try {
      await addConfigHost({ name: f.name.trim(), address: f.address.trim(), port, key: f.key.trim() || undefined });
    } catch (e) {
      const field = e instanceof AppError ? (e.data as { field?: string } | undefined)?.field : undefined;
      return void setError({ field, text: errorText(e) });
    }
    void choose(f.name.trim());
  };
  return (
    <Dialog title={t('remote.hosts.add')} probe="overlay.remote-add" onClose={() => go({ at: 'hosts' })} onSubmit={() => void submit()}>
      <For each={FIELDS}>
        {(k) => (
          <>
            <label class="fl">
              <span>{t(`remote.add.${k}`)}</span>
              <input
                class="ovfield"
                spellcheck={false}
                autocapitalize="off"
                placeholder={k === 'address' ? t('remote.add.addressHint') : k === 'key' ? t('remote.add.keyHint') : ''}
                value={form()[k]}
                onInput={(e) => {
                  const value = e.currentTarget.value;
                  setForm((f) => ({ ...f, [k]: value }));
                  setError(null);
                }}
              />
            </label>
            <Show when={error()?.field === k}>
              <div class="ferr">{error()!.text}</div>
            </Show>
          </>
        )}
      </For>
      <Show when={error() && !error()!.field}>
        <div class="ferr">{error()!.text}</div>
      </Show>
      <div class="bt">
        <button type="button" class="btn2" onClick={() => go({ at: 'hosts' })}>
          {t('shell.common.cancel')}
        </button>
        <button type="button" class="btn2 pri" onClick={() => void submit()}>
          {t('remote.add.submit')}
        </button>
      </div>
    </Dialog>
  );
}

function FolderPicker(props: { host: Device }) {
  const home = () => homeOf(props.host) ?? '/';
  const os = () => connOf(props.host).platform?.os ?? (paths.isWindows(home()) ? 'windows' : 'macos');
  const [text, setText] = createSignal(paths.show(paths.join(home(), ''), os()));
  const typed = createMemo(() => splitTyped(text(), home()));
  const dir = createMemo(() => os() === 'windows' && !text().trim() ? null : typed().dir);
  const [entries, setEntries] = createSignal<{ name: string; isDir: boolean }[]>([]);
  const [error, setError] = createSignal<string | null>(null);
  let seq = 0;
  createEffect(
    on(dir, (d) => {
      const mine = ++seq;
      const pending = d === null
        ? fsDrives(props.host).then((drives) => drives.map((drive) => ({ name: drive.slice(0, 2), isDir: true })))
        : fsList(refOf(props.host, d));
      pending.then(
        (list) => mine === seq && (setEntries(list), setError(null)),
        (e) => mine === seq && (setEntries([]), setError(errorText(e))),
      );
    }),
  );
  const rows = createMemo(() => [...(dir() === null || dir() === '/' ? [] : ['..']), ...foldersShown(entries(), dir() === null ? '' : typed().name)]);
  const list = createList(() => rows().length);
  let input!: HTMLInputElement;
  const enter = (name: string) => {
    const at = dir();
    if (at === null) setText(paths.show(paths.read(name), os()));
    else if (name === '..') setText(os() === 'windows' && paths.parent(at) === null ? '' : paths.show(parentDir(at), os()));
    else setText(paths.show(paths.join(at, name, ''), os()));
    list.setHi(0);
    input.focus();
  };
  const open = async () => {
    const at = dir();
    if (at === null) {
      const drive = rows()[list.hi()];
      if (drive) enter(drive);
      return;
    }
    const path = paths.normalize(paths.join(at, typed().name)) ?? at;
    const f = flow();
    try {
      await fsList(refOf(props.host, path));
    } catch (e) {
      return void setError(errorText(e));
    }
    f?.done(refOf(props.host, path));
  };
  return (
    <Dialog title={t('remote.folder.title', [props.host])} probe="overlay.remote-folder" onClose={close} onSubmit={() => void open()}>
      <input
        ref={input}
        class="ovfield"
        spellcheck={false}
        value={text()}
        onInput={(e) => setText(e.currentTarget.value)}
        onKeyDown={list.onKey}
      />
      <div class="pick-list">
        <For each={rows()}>
          {(name, i) => (
            <div class="it" classList={{ hi: list.hi() === i() }} data-probe="overlay.remote-folder.row" onMouseEnter={() => list.setHi(i())} onClick={() => enter(name)}>
              <Icon name="folder" size={15} />
              <span class="lb">{name}</span>
            </div>
          )}
        </For>
        <Show when={error()}>
          <p>{error()}</p>
        </Show>
      </div>
      <div class="bt">
        <button type="button" class="btn2" onClick={close}>
          {t('shell.common.cancel')}
        </button>
        <button type="button" class="btn2 pri" onClick={() => void open()}>
          {t('remote.folder.open')}
        </button>
      </div>
    </Dialog>
  );
}

/** `ssh`의 물음. 비밀번호와 키 암호는 이 칸에서 바로 백엔드로 가고 화면 상태에 두지 않는다. */
function Asking(props: { q: Question }) {
  let input: HTMLInputElement | undefined;
  const secret = () => props.q.kind === 'secret';
  const answer = (value: string | null) => void answerQuestion(props.q.id, value).catch(() => undefined);
  const submit = () => {
    if (!secret()) return answer('yes');
    if (input?.value) answer(input.value);
  };
  return (
    <Dialog
      title={t(secret() ? 'remote.ask.login' : 'remote.ask.firstTime', [props.q.host])}
      probe={secret() ? 'overlay.remote-secret' : 'overlay.remote-host-key'}
      onClose={() => answer(null)}
      onSubmit={submit}
    >
      <Show
        when={secret()}
        fallback={
          <>
            <p>{t('remote.ask.compare')}</p>
            <p class="fp">{fingerprint(props.q.prompt)}</p>
          </>
        }
      >
        <p>{props.q.prompt}</p>
        <input ref={input} class="ovfield" type="password" autocomplete="off" />
        <Show when={props.q.again}>
          <p>{t('remote.ask.again')}</p>
        </Show>
      </Show>
      <div class="bt">
        <button type="button" class="btn2" onClick={() => answer(null)}>
          {t('shell.common.cancel')}
        </button>
        <button type="button" class="btn2 pri" onClick={submit}>
          {t('remote.connect')}
        </button>
      </div>
    </Dialog>
  );
}
