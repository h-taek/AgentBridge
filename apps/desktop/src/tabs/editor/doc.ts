// 편집기 탭 하나가 연 파일의 상태(spec/02 6.3절). 그리기(Monaco)와 떨어져 있어 가짜 fs·화면으로 시험한다.
// - 저장: 손을 멈추고 1초 뒤(연속 입력은 미룸), ⌘S·닫기·끝내기는 바로. 마지막으로 읽은 version을 실어 쓰고(fs_write의
//   expectedVersion) conflict면 덮어쓰지 않고 띠를 띄운다.
// - 바깥 변경: 감시 이벤트는 '다시 확인하라'는 신호로만 쓴다. 다시 읽어 version이 같으면(자기 저장의 메아리 — version은 내용
//   해시) 둔다. 다르면 고친 것이 없는 탭은 새 내용으로 바꾸고, 고친 탭은 자동 저장을 멈추고 띠를 띄운다.
// - 읽기·쓰기는 한 줄로 세운다. 저장하는 동안 온 이벤트는 저장이 끝난 뒤 확인해 메아리를 바깥 변경으로 잘못 보지 않는다.
// - 파일이 지워지면 탭은 남기고 deleted를 켠다. 그 뒤 고치면(또는 수정이 남은 채 닫으면) 다시 만들어 저장한다(VS Code).
import { createSignal } from 'solid-js';
import { coalesced } from '../../coalesced';
import type { FsText } from '../../panels/files/api';
import { changeOf, decode, encode, lengthOf, moveOdd, NO_ODD, sameText, slice, type OddEnds, type Text } from './text';

export interface DocFs {
  /** `force`면 큰 파일 확인 기준을 넘어도 내용을 읽는다. `known` 버전 그대로면 내용 없이 `unchanged`다. */
  read(path: string, options?: { force?: boolean; known?: string }): Promise<FsText>;
  write(path: string, content: Iterable<string>, expectedVersion: string | null): Promise<{ version: string }>;
}

/** 편집기 화면. setText는 바뀐 부분만 바꿔 커서·스크롤을 지킨다. */
export interface DocSurface {
  getText(): Text;
  setText(text: Text): void;
  /** 화면이 늦춰 둔 수정(표의 아주 긴 셀)을 지금 글에 넣는다. */
  settle?(): void;
}

/** 사용자가 고친 일. */
export interface DocEdit {
  /** 바뀐 줄들과 새 글의 줄바꿈 수(뒤에서부터, 자리는 바뀌기 전의 것). */
  changes: { start: number; end: number; added: number }[];
  /** 문서 상태의 번호. 되돌리면 앞의 번호로 돌아온다. */
  state: number;
}

/** 되돌리기에 쓰려고 기억하는 상태의 수. */
const STATES = 200;

const newlines = (text: Text) => text.reduce((n, s) => n + s.split('\n').length - 1, 0);

export type DocStatus =
  | { kind: 'loading' }
  | { kind: 'ready' }
  | { kind: 'binary' }
  | { kind: 'tooLarge' }
  /** 이 기기의 남은 메모리로는 열 수 없는 크기다. */
  | { kind: 'noMemory' }
  | { kind: 'error'; message: string };

export const SAVE_DELAY_MS = 1000;
/** 큰 파일은 저장할 때마다 전부 다시 쓴다. 앞선 저장에 걸린 시간의 이 배수만큼 손을 멈춰야 자동 저장한다(쓰는 데 드는 시간이 5분의 1을 넘지 않게). */
const SAVE_REST = 4;
/** 닫기 전 저장을 기다리는 시한. 넘기면 그 탭은 '저장하지 못함'으로 묻는다. 큰 파일은 1억 글자에 2초씩 더 기다린다. */
export const SETTLE_LIMIT_MS = 5000;
const SETTLE_CHARS_PER_MS = 50_000;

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
  readonly theirs: () => Text | 'noMemory' | null;
  /** 마지막 저장이 오류로 실패했다(충돌은 띠). 다음 저장이 되거나 디스크 내용으로 바뀌면 풀린다. */
  readonly saveFailed: () => boolean;
  private readonly setSaveFailed: (on: boolean) => void;
  private readonly setStatus: (s: DocStatus) => void;
  private readonly setBandSig: (on: boolean) => void;
  private readonly setDeleted: (on: boolean) => void;
  private readonly setTheirs: (text: Text | 'noMemory' | null) => void;

  /** 디스크와 같다고 아는 마지막 내용(줄 끝은 LF로 맞춘 것)과 그 version. */
  private base: { text: Text; version: string } | null = null;
  /** 디스크 파일의 줄 끝과 BOM. 저장할 때 이 표기로 되돌려 쓴다. */
  private form = { eol: '\n', bom: false };
  /** 화면의 글에서 줄 끝이 다른 줄들. 고치는 대로 따라간다. */
  private odd: OddEnds = NO_ODD;
  /** 문서 상태마다의 `odd`. 지운 줄을 되돌리면 그 줄 끝도 돌아온다. */
  private readonly oddAt = new Map<number, OddEnds>();
  /** 마지막 저장에 걸린 시간. */
  private took = 0;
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
    const [theirs, setTheirs] = createSignal<Text | 'noMemory' | null>(null);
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
  get text(): Text {
    return this.base?.text ?? [];
  }

  /** 저장하지 않은 수정이 있다. */
  dirty(): boolean {
    return !!this.surface && !!this.base && !sameText(this.surface.getText(), this.base.text);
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

  /** 사용자가 고쳤다. 띠가 떠 있으면 저장하지 않는다. 바뀐 곳(`edit`)을 모르면 섞인 줄 끝은 많은 쪽으로 통일한다. */
  edited(edit?: DocEdit): void {
    this.edits++;
    this.follow(edit);
    // 되돌리기로 디스크 내용에 돌아왔으면 저장 실패 표시도 푼다.
    if (this.saveFailed() && !this.dirty()) this.setSaveFailed(false);
    if (this.band()) return;
    this.cancelTimer();
    this.timer = setTimeout(() => {
      this.timer = undefined;
      void this.enqueue(() => this.save());
    }, Math.max(SAVE_DELAY_MS, this.took * SAVE_REST));
  }

  private follow(edit?: DocEdit): void {
    if (this.odd.lines.length === 0 && this.oddAt.size === 0) return;
    if (!edit) {
      this.odd = NO_ODD;
      this.oddAt.clear();
      return;
    }
    this.odd = this.oddAt.get(edit.state) ?? moveOdd(this.odd, edit.changes);
    this.oddAt.set(edit.state, this.odd);
    if (this.oddAt.size > STATES) this.oddAt.delete(this.oddAt.keys().next().value!);
  }

  /** 편집기 문서를 만들었다. `state`는 고치기 전의 상태 번호다. */
  started(state: number): void {
    if (this.odd.lines.length > 0) this.oddAt.set(state, this.odd);
  }

  /** ⌘S. 띠가 떠 있으면 아무것도 하지 않는다. */
  saveNow(): Promise<void> {
    if (this.band()) return this.queue;
    this.cancelTimer();
    return this.enqueue(() => this.save());
  }

  /** 닫기·끝내기 전: 걸린 저장을 바로 한다. 띠가 뜬 탭은 쓰지 않는다(닫기 확인이 '내 수정 버림'을 묻는다). */
  flush(): Promise<void> {
    this.surface?.settle?.();
    const pending = this.timer !== undefined;
    this.cancelTimer();
    if (this.band() || (!pending && !this.dirty())) return this.queue;
    // 화면은 곧 사라지므로 지금 글을 잡아 둔다.
    const [text, odd] = [this.surface?.getText(), this.odd];
    return this.enqueue(() => this.save(text, odd));
  }

  /**
   * 닫기 확인을 모을 때: 걸린 저장을 마치고, 그동안 더 친 글도 저장한다. `limitMs` 안에 끝나지 않으면(저장이 멈춤) false.
   * 저장이 실패하거나 충돌한 것은 saveFailed·band로 남는다.
   */
  async settle(limitMs = SETTLE_LIMIT_MS + lengthOf(this.text) / SETTLE_CHARS_PER_MS): Promise<boolean> {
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
      let r: FsText;
      try {
        r = await this.reread();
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
        this.adopt(await this.reread());
        this.fitOdd();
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
      const { content, noMemory } = await this.reread();
      // 두 벌을 들 메모리가 없으면 비교만 하지 못한다. 띠의 다른 단추는 그대로 쓴다.
      this.setTheirs(noMemory ? 'noMemory' : decode(content ?? []).text);
    } catch {
      this.setTheirs([]);
    }
  }

  /** 이미 연 파일을 다시 읽는다. 그사이 커졌어도 열어 둔 파일이라 크기를 다시 묻지 않는다. */
  private reread(known?: string): Promise<FsText> {
    return this.fs.read(this.currentPath, { force: true, known });
  }

  /** 큰 파일 안내에서 사용자가 열기를 확인했다. 이 탭은 이후 확인 없이 읽는다. */
  openAnyway(): Promise<void> {
    this.forced = true;
    // 읽는 동안 단추를 거둔다. 또 누르면 큰 파일을 겹쳐 읽는다.
    this.setStatus({ kind: 'loading' });
    return this.load();
  }

  private async load(): Promise<void> {
    try {
      const r = await this.fs.read(this.currentPath, { force: this.forced });
      this.setDeleted(false);
      this.adopt(r);
      this.setStatus(r.content === null ? this.unreadable(r) : { kind: 'ready' });
    } catch (e) {
      if (kindOf(e) !== 'not-found') {
        this.setStatus({ kind: 'error', message: messageOf(e) });
        return;
      }
      // 지워진 파일(다시 켠 앱이 되살린 탭 등): 빈 내용으로 열고 '(삭제됨)'. 고치면 다시 만든다.
      this.base = { text: [], version: '' };
      this.form = { eol: '\n', bom: false };
      this.odd = NO_ODD;
      this.setDeleted(true);
      this.setStatus({ kind: 'ready' });
    }
  }

  private unreadable(r: FsText): DocStatus {
    return { kind: r.noMemory ? 'noMemory' : r.tooLarge ? 'tooLarge' : 'binary' };
  }

  /** 읽은 내용을 화면에 넣고 기준으로 삼는다. 글자가 아니게 됐으면 안내로 바꾼다. */
  private applyRead(r: FsText, decoded = decode(r.content ?? [])): void {
    this.adopt(r, decoded);
    this.setSaveFailed(false);
    if (r.content === null) {
      this.setStatus(this.unreadable(r));
      return;
    }
    this.surface?.setText(this.base!.text);
  }

  /** 읽은 내용을 기준으로 삼는다: 줄 끝을 LF로 맞춰 두고 파일의 줄 끝은 따로 기억한다. */
  private adopt(r: FsText, { text, eol, bom, odd } = decode(r.content ?? [])): void {
    this.form = { eol, bom };
    this.odd = odd;
    this.oddAt.clear();
    this.base = { text, version: r.version };
  }

  /** 디스크에서 읽은 `odd`를, 디스크와 다른 내 글의 줄에 맞춘다. */
  private fitOdd(): void {
    if (this.odd.lines.length === 0 || !this.surface || !this.base) return;
    const change = changeOf(this.base.text, this.surface.getText());
    if (!change) return;
    const start = newlines(slice(this.base.text, 0, change.start)) + 1;
    const end = start + newlines(slice(this.base.text, change.start, change.end));
    this.odd = moveOdd(this.odd, [{ start, end, added: newlines(change.insert) }]);
  }

  private async check(): Promise<void> {
    this.surface?.settle?.();
    if (this.disposed) return;
    if (this.status().kind !== 'ready') return this.load();
    let r: FsText;
    try {
      r = await this.reread(this.base?.version);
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
    if (r.unchanged || (this.base && r.version === this.base.version)) return this.saveLost();
    const disk = decode(r.content ?? []);
    if (this.base && r.content !== null && sameText(disk.text, this.base.text)) {
      // 줄 끝 표기만 바뀐 바깥 변경: 충돌이 아니다. 버전과 줄 끝만 새로 알고 내 수정은 그대로 이어 저장한다.
      this.adopt(r, disk);
      this.fitOdd();
      return this.saveLost();
    }
    if (!this.dirty()) {
      this.applyRead(r, disk);
      return;
    }
    if (r.content !== null && this.surface && sameText(disk.text, this.surface.getText())) {
      // 바깥에서 내 수정과 같은 내용이 됐다.
      this.adopt(r, disk);
      this.setSaveFailed(false);
      return;
    }
    this.cancelTimer();
    this.setBand(true);
    this.setTheirs(r.noMemory ? 'noMemory' : disk.text);
  }

  /** 원격 연결이 끊겨 하지 못한 저장이 있다. */
  private lost = false;

  /** 다시 붙어 파일이 그대로임을 확인했다: 하지 못한 저장을 한다. */
  private async saveLost(): Promise<void> {
    if (this.lost) await this.save();
  }

  /** `text`가 없으면 화면의 지금 글을 쓴다. */
  private async save(text = this.surface?.getText(), odd = this.odd): Promise<void> {
    if (this.band() || text === undefined || !this.base || this.status().kind !== 'ready') return;
    if (sameText(text, this.base.text) && !this.deleted()) return;
    const recreate = this.deleted();
    this.lost = false;
    try {
      const from = performance.now();
      const { version } = await this.fs.write(this.currentPath, encode(text, { ...this.form, odd }), recreate ? null : this.base.version);
      this.took = performance.now() - from;
      this.base = { text, version };
      this.setDeleted(false);
      this.setSaveFailed(false);
    } catch (e) {
      const diskVersion = (e as { data?: { diskVersion?: unknown } }).data?.diskVersion;
      if (kindOf(e) === 'conflict' && diskVersion === null) {
        // 지워진 뒤 이벤트가 닿기 전에 저장했다: 다시 만든다.
        this.setDeleted(true);
        return this.save(text, odd);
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
