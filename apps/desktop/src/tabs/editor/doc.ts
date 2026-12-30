// 편집기 탭 하나가 연 파일의 상태(spec/02 6.3절). 그리기(CodeMirror)와 떨어져 있어 가짜 fs·화면으로 시험한다.
// - 저장: 손을 멈추고 1초 뒤(연속 입력은 미룸), ⌘S·닫기·끝내기는 바로. 마지막으로 읽은 version을 실어 쓰고(fs_write의
//   expectedVersion) conflict면 덮어쓰지 않고 띠를 띄운다.
// - 바깥 변경: 감시 이벤트는 '다시 확인하라'는 신호로만 쓴다. 다시 읽어 version이 같으면(자기 저장의 메아리 — version은 내용
//   해시) 둔다. 다르면 고친 것이 없는 탭은 새 내용으로 바꾸고, 고친 탭은 자동 저장을 멈추고 띠를 띄운다.
// - 읽기·쓰기는 한 줄로 세운다. 저장하는 동안 온 이벤트는 저장이 끝난 뒤 확인해 메아리를 바깥 변경으로 잘못 보지 않는다.
// - 파일이 지워지면 탭은 남기고 deleted를 켠다. 그 뒤 고치면(또는 수정이 남은 채 닫으면) 다시 만들어 저장한다(VS Code).
import { createSignal } from 'solid-js';
import { coalesced } from '../../coalesced';
import type { FsReadResult } from '../../panels/files/api';

export interface DocFs {
  /** `force`면 큰 파일 확인 기준을 넘어도 내용을 읽는다. */
  read(path: string, force?: boolean): Promise<FsReadResult>;
  write(path: string, content: string, expectedVersion: string | null): Promise<{ version: string }>;
}

/** 편집기 화면. setText는 바뀐 부분만 바꿔 커서·스크롤을 지킨다. */
export interface DocSurface {
  getText(): string;
  setText(text: string): void;
}

export type DocStatus =
  | { kind: 'loading' }
  | { kind: 'ready' }
  | { kind: 'binary' }
  /** `final`이면 확인해도 열 수 없는 크기다. */
  | { kind: 'tooLarge'; final: boolean }
  | { kind: 'error'; message: string };

/** CodeMirror가 줄을 나누는 방식(`\r\n`·`\r`·`\n`). 화면의 글과 비교하는 모든 글은 이 표기(LF)로 맞춘다. */
export const normalizeEol = (text: string): string => text.replace(/\r\n?/g, '\n');

/** 파일이 쓰는 줄 끝: 가장 많은 쪽(같으면 LF). 섞여 있으면 많은 쪽으로 통일해 저장한다. */
export function detectEol(text: string): string {
  const crlf = (text.match(/\r\n/g) ?? []).length;
  const cr = (text.match(/\r(?!\n)/g) ?? []).length;
  const lf = (text.match(/(?<!\r)\n/g) ?? []).length;
  if (crlf > lf && crlf >= cr) return '\r\n';
  if (cr > lf && cr > crlf) return '\r';
  return '\n';
}

export const SAVE_DELAY_MS = 1000;
/** 닫기 전 저장을 기다리는 시한. 넘기면 그 탭은 '저장하지 못함'으로 묻는다. */
export const SETTLE_LIMIT_MS = 5000;

interface ErrorLike {
  kind?: unknown;
  data?: unknown;
  message?: unknown;
}

const kindOf = (e: unknown) => (e as ErrorLike | null)?.kind;
const messageOf = (e: unknown) => {
  const m = (e as ErrorLike | null)?.message;
  return typeof m === 'string' ? m : String(e);
};

export class FileDoc {
  readonly status: () => DocStatus;
  readonly band: () => boolean;
  readonly deleted: () => boolean;
  /** 띠가 떴을 때의 디스크 내용(비교 화면의 왼쪽). */
  readonly theirs: () => string | null;
  /** 마지막 저장이 오류로 실패했다(충돌은 띠). 다음 저장이 되거나 디스크 내용으로 바뀌면 풀린다. */
  readonly saveFailed: () => boolean;
  private readonly setSaveFailed: (on: boolean) => void;
  private readonly setStatus: (s: DocStatus) => void;
  private readonly setBandSig: (on: boolean) => void;
  private readonly setDeleted: (on: boolean) => void;
  private readonly setTheirs: (text: string | null) => void;

  /** 디스크와 같다고 아는 마지막 내용(줄 끝은 LF로 맞춘 것)과 그 version. */
  private base: { text: string; version: string } | null = null;
  /** 디스크 파일의 줄 끝. 저장할 때 이 표기로 되돌려 쓴다. */
  private eol = '\n';
  /** 큰 파일 열기를 확인했다. */
  private forced = false;
  private surface: DocSurface | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private queue: Promise<void> = Promise.resolve();
  private edits = 0;
  /** 마지막 settle이 시한을 넘겼고 그 저장이 아직 안 끝났다(앱 종료는 다시 기다리지 않는다). */
  private stalled = false;
  private disposed = false;

  constructor(
    private readonly fs: DocFs,
    private currentPath: string,
    private readonly onError: (message: string) => void = () => {},
  ) {
    const [status, setStatus] = createSignal<DocStatus>({ kind: 'loading' });
    const [band, setBand] = createSignal(false);
    const [deleted, setDeleted] = createSignal(false);
    const [theirs, setTheirs] = createSignal<string | null>(null);
    const [saveFailed, setSaveFailed] = createSignal(false);
    this.saveFailed = saveFailed;
    this.setSaveFailed = (v) => setSaveFailed(v);
    this.status = status;
    this.band = band;
    this.deleted = deleted;
    this.theirs = theirs;
    this.setStatus = (v) => setStatus(v);
    this.setBandSig = (v) => setBand(v);
    this.setDeleted = (v) => setDeleted(v);
    this.setTheirs = (v) => setTheirs(v);
  }

  get path(): string {
    return this.currentPath;
  }

  /** 처음 읽은 내용(화면을 만들 때 쓴다). */
  get text(): string {
    return this.base?.text ?? '';
  }

  /** 저장하지 않은 수정이 있다. */
  dirty(): boolean {
    return !!this.surface && !!this.base && this.surface.getText() !== this.base.text;
  }

  attach(surface: DocSurface | null): void {
    this.surface = surface;
  }

  open(): Promise<void> {
    return this.enqueue(() => this.load());
  }

  /** 사용자 수정 세대. 고칠 때마다 는다(닫기 확정 직전에 settle 뒤 새 수정이 있었는지 본다). */
  get generation(): number {
    return this.edits;
  }

  /** 사용자가 고쳤다. 띠가 떠 있으면 저장하지 않는다. */
  edited(): void {
    this.edits++;
    // 되돌리기로 디스크 내용에 돌아왔으면 저장 실패 표시도 푼다.
    if (!this.dirty()) this.setSaveFailed(false);
    if (this.band()) return;
    this.cancelTimer();
    this.timer = setTimeout(() => {
      this.timer = undefined;
      void this.enqueue(() => this.save());
    }, SAVE_DELAY_MS);
  }

  /** ⌘S. 띠가 떠 있으면 아무것도 하지 않는다. */
  saveNow(): Promise<void> {
    if (this.band()) return this.queue;
    this.cancelTimer();
    return this.enqueue(() => this.save());
  }

  /** 닫기·끝내기 전: 걸린 저장을 바로 한다. 띠가 뜬 탭은 쓰지 않는다(닫기 확인이 '내 수정 버림'을 묻는다). */
  flush(): Promise<void> {
    const pending = this.timer !== undefined;
    this.cancelTimer();
    if (this.band() || (!pending && !this.dirty())) return this.queue;
    // 화면은 곧 사라지므로 지금 글을 잡아 둔다.
    const text = this.surface?.getText();
    return this.enqueue(() => this.save(text));
  }

  /**
   * 닫기 확인을 모을 때: 걸린 저장을 마치고, 그동안 더 친 글도 저장한다. `limitMs` 안에 끝나지 않으면(저장이 멈춤) false.
   * 저장이 실패하거나 충돌한 것은 saveFailed·band로 남는다.
   */
  async settle(limitMs = SETTLE_LIMIT_MS): Promise<boolean> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<boolean>((r) => (timer = setTimeout(() => r(false), limitMs)));
    const work = (async () => {
      for (;;) {
        const before = this.edits;
        await this.flush();
        if (this.edits === before) return true;
      }
    })();
    try {
      const done = await Promise.race([work, timeout]);
      if (!done) {
        this.stalled = true;
        void work.then(() => (this.stalled = false));
      }
      return done;
    } finally {
      clearTimeout(timer);
    }
  }

  /**
   * 앱 종료 처리기(beforeQuit): 그때 내용으로 마지막 저장을 한다. 앞서 시한을 넘겨 '저장하지 못함'으로 확인받은 저장이
   * 아직 멈춰 있으면 기다리지 않는다.
   */
  quitFlush(): Promise<void> {
    const saved = this.flush();
    return this.stalled ? Promise.resolve() : saved;
  }

  /** 감시가 이 경로(또는 그 위 폴더)의 변경을 알렸다. 확인하는 동안 온 알림은 한 번으로 묶는다. */
  readonly externalChange = coalesced(() => this.enqueue(() => this.check()));

  /** 탭 경로가 바뀌었다(이름 바꾸기). 새 경로로 다시 확인한다 — 내용이 같으면 수정과 되돌리기 기록이 그대로 남는다. */
  setPath(path: string): Promise<void> {
    if (path === this.currentPath) return this.queue;
    this.currentPath = path;
    return this.enqueue(() => this.check());
  }

  /** 띠 '디스크 것으로': 내 수정을 버리고 다시 읽는다. */
  keepDisk(): Promise<void> {
    return this.enqueue(async () => {
      this.cancelTimer();
      this.setBand(false);
      let r: FsReadResult;
      try {
        r = await this.fs.read(this.currentPath, this.forced);
      } catch (e) {
        if (kindOf(e) !== 'not-found') {
          this.onError(messageOf(e));
          return;
        }
        // 지워졌다: 내 수정을 버리고 마지막으로 안 내용으로 되돌린 채 '(삭제됨)'으로 둔다.
        this.setDeleted(true);
        this.setSaveFailed(false);
        if (this.base) this.surface?.setText(this.base.text);
        return;
      }
      this.setDeleted(false);
      this.applyRead(r);
    });
  }

  /** 띠 '내 것으로': 디스크를 다시 읽은 version으로 내 수정을 쓴다. 그 사이 또 바뀌면 띠가 다시 뜬다. */
  keepMine(): Promise<void> {
    return this.enqueue(async () => {
      this.setBand(false);
      try {
        const r = await this.fs.read(this.currentPath, this.forced);
        this.adopt(r);
      } catch (e) {
        if (kindOf(e) !== 'not-found') {
          this.setBand(true);
          this.onError(messageOf(e));
          return;
        }
        this.setDeleted(true);
      }
      await this.save();
    });
  }

  /** 탭이 닫혔다. 앞서 건 저장(flush)은 마저 하고, 확인·다시 읽기는 하지 않는다. */
  dispose(): void {
    this.disposed = true;
    this.cancelTimer();
    this.surface = null;
  }

  // ─── 안쪽 ───

  private enqueue(job: () => Promise<void>): Promise<void> {
    this.queue = this.queue.then(job).catch((e) => this.onError(messageOf(e)));
    return this.queue;
  }

  private cancelTimer(): void {
    clearTimeout(this.timer);
    this.timer = undefined;
  }

  private setBand(on: boolean): void {
    this.setBandSig(on);
    if (!on) this.setTheirs(null);
  }

  private async raiseBand(): Promise<void> {
    this.cancelTimer();
    this.setBand(true);
    try {
      const r = await this.fs.read(this.currentPath, this.forced);
      this.setTheirs(normalizeEol(r.content ?? ''));
    } catch {
      this.setTheirs('');
    }
  }

  /** 큰 파일 안내에서 사용자가 열기를 확인했다. 이 탭은 이후 확인 없이 읽는다. */
  openAnyway(): Promise<void> {
    this.forced = true;
    return this.load();
  }

  private async load(): Promise<void> {
    try {
      const r = await this.fs.read(this.currentPath, this.forced);
      this.setDeleted(false);
      this.adopt(r);
      this.setStatus(r.tooLarge ? { kind: 'tooLarge', final: !!r.tooLargeToOpen } : r.binary || r.content === null ? { kind: 'binary' } : { kind: 'ready' });
    } catch (e) {
      if (kindOf(e) !== 'not-found') {
        this.setStatus({ kind: 'error', message: messageOf(e) });
        return;
      }
      // 지워진 파일(다시 켠 앱이 되살린 탭 등): 빈 내용으로 열고 '(삭제됨)'. 고치면 다시 만든다.
      this.base = { text: '', version: '' };
      this.eol = '\n';
      this.setDeleted(true);
      this.setStatus({ kind: 'ready' });
    }
  }

  /** 읽은 내용을 화면에 넣고 기준으로 삼는다. 글자가 아니게 됐으면 안내로 바꾼다. */
  private applyRead(r: FsReadResult): void {
    this.adopt(r);
    this.setSaveFailed(false);
    if (r.content === null) {
      this.setStatus(r.tooLarge ? { kind: 'tooLarge', final: !!r.tooLargeToOpen } : { kind: 'binary' });
      return;
    }
    this.surface?.setText(this.base!.text);
  }

  /** 읽은 내용을 기준으로 삼는다: 줄 끝을 LF로 맞춰 두고 파일의 줄 끝은 따로 기억한다. */
  private adopt(r: FsReadResult): void {
    const raw = r.content ?? '';
    this.eol = detectEol(raw);
    this.base = { text: normalizeEol(raw), version: r.version };
  }

  private async check(): Promise<void> {
    if (this.disposed) return;
    if (this.status().kind !== 'ready') return this.load();
    let r: FsReadResult;
    try {
      r = await this.fs.read(this.currentPath, this.forced);
    } catch (e) {
      if (kindOf(e) === 'not-found') {
        // 지워짐: 걸린 저장은 거두고, 그 뒤 고치거나 수정이 남은 채 닫으면 다시 만든다.
        this.cancelTimer();
        this.setDeleted(true);
      } else {
        this.onError(messageOf(e));
      }
      return;
    }
    this.setDeleted(false);
    if (this.base && r.version === this.base.version) return this.saveLost();
    if (this.base && r.content !== null && normalizeEol(r.content) === this.base.text) {
      // 줄 끝 표기만 바뀐 바깥 변경: 충돌이 아니다. 버전과 줄 끝만 새로 알고 내 수정은 그대로 이어 저장한다.
      this.adopt(r);
      return this.saveLost();
    }
    if (!this.dirty()) {
      this.applyRead(r);
      return;
    }
    if (r.content !== null && normalizeEol(r.content) === this.surface?.getText()) {
      // 바깥에서 내 수정과 같은 내용이 됐다.
      this.adopt(r);
      this.setSaveFailed(false);
      return;
    }
    this.cancelTimer();
    this.setBand(true);
    this.setTheirs(normalizeEol(r.content ?? ''));
  }

  /** 원격 연결이 끊겨 하지 못한 저장이 있다. */
  private lost = false;

  /** 다시 붙어 파일이 그대로임을 확인했다: 하지 못한 저장을 한다. */
  private async saveLost(): Promise<void> {
    if (this.lost) await this.save();
  }

  /** `text`가 없으면 화면의 지금 글을 쓴다. */
  private async save(text = this.surface?.getText()): Promise<void> {
    if (this.band() || text === undefined || !this.base || this.status().kind !== 'ready') return;
    if (text === this.base.text && !this.deleted()) return;
    const recreate = this.deleted();
    this.lost = false;
    try {
      const onDisk = this.eol === '\n' ? text : text.replace(/\n/g, this.eol);
      const { version } = await this.fs.write(this.currentPath, onDisk, recreate ? null : this.base.version);
      this.base = { text, version };
      this.setDeleted(false);
      this.setSaveFailed(false);
    } catch (e) {
      const diskVersion = (e as { data?: { diskVersion?: unknown } }).data?.diskVersion;
      if (kindOf(e) === 'conflict' && diskVersion === null) {
        // 지워진 뒤 이벤트가 닿기 전에 저장했다: 다시 만든다.
        this.setDeleted(true);
        return this.save(text);
      }
      if (kindOf(e) === 'conflict') {
        await this.raiseBand();
        return;
      }
      this.lost = kindOf(e) === 'unavailable';
      this.setSaveFailed(true);
      // 끊김은 탭의 띠가 보이고, 다시 붙으면 저절로 저장한다.
      if (!this.lost) this.onError(messageOf(e));
    }
  }
}
