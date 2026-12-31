// JSON 접기(목업 17 '접기'). 꺾쇠는 접을 수 있는 줄에 마우스를 올렸을 때만 글 바로 앞에 끼워 넣고, 접힌 줄에는 '…'와 닫는 괄호를 붙인다. 둘 다
// Monaco가 줄의 일부로 그려, 글이 밀려도 커서와 선택의 자리가 맞는다.
// Monaco의 접기는 쓰지 않는다 — 큰 문서(20MB, 30만 줄)에서 꺼지고, 묶음이 많으면 앞쪽만 접히고, 꺾쇠를 줄 번호 옆에만 둔다.
import { Range, type editor } from 'monaco-editor/editor/editor.api.js';
import { lastLineOf } from './large';

type Model = editor.ITextModel;

/** 마우스를 올린 순간 짝을 찾아보는 글자 수. 더 길면 접을 수 있다고 본다. */
const GLANCE = 1 << 20;
/** 한 번에 보는 글자 수와, 화면을 붙들지 않게 쉬는 간격. */
const STEP = 1 << 20;
const BREATHE_MS = 12;

/** 괄호를 센다. 글자와 주석(jsonc) 안의 괄호는 세지 않는다. */
class Depth {
  value = 0;
  private comment = false;

  /** `text`(줄의 처음부터)를 지난다. `until`이면 깊이가 0이 되는 자리에서 멈춰 그 자리를 돌려준다. */
  pass(text: string, until: boolean): number {
    for (let p = 0; p < text.length; p++) {
      if (this.comment) {
        const end = text.indexOf('*/', p);
        if (end < 0) return -1;
        this.comment = false;
        p = end + 1;
        continue;
      }
      const c = text.charCodeAt(p);
      if (c === 34) {
        // JSON의 글은 줄을 넘지 않는다. 닫지 않은 따옴표는 그 줄에서 끝난 것으로 본다.
        for (p++; p < text.length; p++) {
          const d = text.charCodeAt(p);
          if (d === 34 || d === 10) break;
          if (d === 92) p++;
        }
      } else if (c === 123 || c === 91) this.value++;
      else if (c === 125 || c === 93) {
        if (this.value > 0) this.value--;
        if (until && this.value === 0) return p;
      } else if (c === 47) {
        const next = text.charCodeAt(p + 1);
        if (next === 47) {
          const end = text.indexOf('\n', p);
          if (end < 0) return -1;
          p = end;
        } else if (next === 42) {
          this.comment = true;
          p++;
        }
      }
    }
    return -1;
  }
}

const textOf = (model: Model, from: number, to: number) => model.getValueInRange(new Range(from, 1, to, model.getLineMaxColumn(to)));

const countLines = (text: string, to: number) => {
  let n = 0;
  for (let at = text.indexOf('\n'); at >= 0 && at < to; at = text.indexOf('\n', at + 1)) n++;
  return n;
};

/** `line`에서 열린 묶음이 닫히는 줄을 조각마다 찾는다. 찾으면 그 줄, 열린 묶음이 없거나 끝까지 닫히지 않으면 null이다. 아직 모르면 undefined를 준다. */
export function* closing(model: Model, line: number): Generator<undefined, number | null> {
  const depth = new Depth();
  depth.pass(model.getLineContent(line), false);
  if (depth.value === 0) return null;
  for (let from = line + 1; from <= model.getLineCount(); ) {
    const to = lastLineOf(model, from, STEP);
    const text = textOf(model, from, to);
    const at = depth.pass(text, true);
    if (at >= 0) return from + countLines(text, at);
    from = to + 1;
    yield undefined;
  }
  return null;
}

/** 바로 알 수 있는 만큼만 본다. 모르면 undefined다. */
function glance(model: Model, line: number): number | null | undefined {
  const search = closing(model, line);
  for (let seen = 0; seen < GLANCE; seen += STEP) {
    const r = search.next();
    if (r.done) return r.value;
  }
  return undefined;
}

const isLarge = (model: Model) => (model as Model & { isTooLargeForTokenization(): boolean }).isTooLargeForTokenization();

interface Fold {
  /** 접은 줄부터 닫는 줄까지. 고쳐도 따라간다. */
  id: string;
  start: number;
  end: number;
}

export interface JsonFolding {
  /** JSON 파일인가에 따라 켜고 끈다. */
  enable(on: boolean): void;
  /** 접어 둔 묶음. 편집기를 새로 만들 때 `fold`로 옮긴다. */
  folded(): { start: number; end: number }[];
  fold(list: readonly { start: number; end: number }[]): void;
}

/**
 * `reattach`: 문서를 편집기에서 떼었다 다시 붙인다. 큰 문서는 줄을 그대로 비추는 가벼운 화면이라 줄을 숨기지 못한다. `full`이면 보통 문서처럼
 * 붙인다 — 붙이는 데 몇 초가 걸리고 줄을 넣고 뺄 때도 느려지므로(천만 줄에 0.3초), 접은 것이 있는 동안만 그렇게 둔다.
 */
export function createJsonFolding(editor: editor.ICodeEditor, reattach: (full: boolean) => void): JsonFolding {
  let on = false;
  let folds: Fold[] = [];
  let hovered: number | null = null;
  let pointer: { x: number; y: number } | null = null;
  let busy = false;
  let full = false;
  let attaching = false;
  const chevron = editor.createDecorationsCollection();
  const tails = editor.createDecorationsCollection();

  const spanOf = (start: number, end: number) => ({
    range: new Range(start, 1, end, editor.getModel()!.getLineMaxColumn(end)),
    options: { description: 'json-fold', stickiness: 1 /* NeverGrowsWhenTypingAtEdges */ },
  });
  /** 접은 묶음의 닫는 줄이 닫는 괄호뿐이면 함께 숨기고 '…' 뒤에 붙인다. */
  const lastText = (end: number) => {
    const text = editor.getModel()!.getLineContent(end);
    return text.length < 1000 && /^\s*[}\]]+,?\s*$/.test(text) ? text.trim() : null;
  };

  /** 접은 것을 화면에 맞춘다. */
  const draw = () => {
    const model = editor.getModel();
    if (!model) return;
    const hidden: Range[] = [];
    tails.set(
      folds.map(({ start, end }) => {
        const last = lastText(end);
        const to = last === null ? end - 1 : end;
        if (to > start) hidden.push(new Range(start + 1, 1, to, 1));
        const column = model.getLineMaxColumn(start);
        return {
          range: new Range(start, column, start, column),
          options: {
            description: 'json-fold-tail',
            showIfCollapsed: true,
            before: { content: '…', inlineClassName: 'json-more', inlineClassNameAffectsLetterSpacing: true, cursorStops: 3 /* None */ },
            ...(last && { after: { content: last, inlineClassName: 'json-last', cursorStops: 3 } }),
          },
        };
      }),
    );
    (editor as editor.ICodeEditor & { setHiddenAreas(ranges: Range[], source: string): void }).setHiddenAreas(hidden, 'json-fold');
    point();
  };

  /** 마우스를 올린 줄의 글 앞에 꺾쇠를 끼운다. */
  const point = () => {
    const model = editor.getModel();
    if (!model || hovered === null || hovered > model.getLineCount()) return void chevron.clear();
    const line = hovered;
    const shut = folds.some((f) => f.start === line);
    const end = shut ? line + 1 : glance(model, line);
    if (end === null || end === line) return void chevron.clear();
    const column = model.getLineFirstNonWhitespaceColumn(line);
    chevron.set([
      {
        range: new Range(line, column, line, column + 1),
        options: { beforeContentClassName: `json-chevron${shut ? ' shut' : ''}` },
      },
    ]);
  };
  const hover = (line: number | null) => {
    if (line === hovered) return;
    hovered = line;
    point();
  };

  const add = (start: number, end: number) => {
    const model = editor.getModel()!;
    // 숨을 줄에 있던 커서는 접은 줄 끝으로 옮긴다.
    const inside = (line: number) => line > start && line <= end;
    const selections = editor.getSelections() ?? [];
    if (selections.some((s) => inside(s.startLineNumber) || inside(s.endLineNumber))) editor.setPosition({ lineNumber: start, column: model.getLineMaxColumn(start) });
    const [id] = model.deltaDecorations([], [spanOf(start, end)]);
    // 안쪽에 접혀 있던 것은 그대로 두어, 펴면 다시 접힌 채로 보인다.
    folds = [...folds, { id, start, end }].sort((a, b) => a.start - b.start);
    if (!full && isLarge(model)) attach(true);
    draw();
  };
  const attach = (next: boolean) => {
    full = next;
    attaching = true;
    try {
      reattach(next);
    } finally {
      attaching = false;
    }
  };
  const drop = (gone: (f: Fold) => boolean) => {
    const out = folds.filter(gone);
    if (out.length === 0) return;
    folds = folds.filter((f) => !out.includes(f));
    editor.getModel()?.deltaDecorations(out.map((f) => f.id), []);
    draw();
    if (full && folds.length === 0) attach(false);
  };

  const toggle = async (line: number) => {
    const model = editor.getModel();
    if (!model || busy) return;
    if (folds.some((f) => f.start === line)) return drop((f) => f.start === line);
    busy = true;
    try {
      const version = model.getVersionId();
      let from = performance.now();
      for (const search = closing(model, line); ; ) {
        const r = search.next();
        if (r.done) {
          if (r.value !== null && r.value > line) add(line, r.value);
          return;
        }
        if (performance.now() - from < BREATHE_MS) continue;
        await new Promise((f) => setTimeout(f, 0));
        // 그사이 고쳤거나 닫혔으면 그만둔다.
        if (editor.getModel() !== model || model.getVersionId() !== version) return;
        from = performance.now();
      }
    } finally {
      busy = false;
    }
  };

  // ─── 마우스 ───

  /** 꺾쇠와 '…'를 누르면 접고 편다. 커서는 옮기지 않는다. */
  const press = (e: PointerEvent) => {
    if (!on || e.button !== 0 || !(e.target as Element).closest?.('.json-chevron, .json-more')) return;
    // 뒤따를 mousedown도 오지 않는다.
    e.preventDefault();
    e.stopPropagation();
    const line = editor.getTargetAtClientPoint(e.clientX, e.clientY)?.position?.lineNumber;
    if (line) void toggle(line);
  };
  const lineAt = (target: editor.IMouseTarget | null) => {
    if (!target?.position) return null;
    const { type } = target;
    if (type === 7 /* CONTENT_EMPTY */ && target.detail.isAfterLines) return null;
    // 줄 번호 칸(2~4)과 글(6 · 7).
    return (type >= 2 && type <= 4) || type === 6 || type === 7 ? target.position.lineNumber : null;
  };

  editor.onMouseMove((e) => {
    if (!on) return;
    pointer = { x: e.event.browserEvent.clientX, y: e.event.browserEvent.clientY };
    // 끌어서 고르는 동안에는 글을 밀지 않는다.
    if (e.event.browserEvent.buttons === 0) hover(lineAt(e.target));
  });
  editor.onMouseLeave(() => {
    pointer = null;
    hover(null);
  });
  editor.onDidScrollChange((e) => {
    if (on && pointer && e.scrollTopChanged) hover(lineAt(editor.getTargetAtClientPoint(pointer.x, pointer.y)));
  });

  // ─── 문서 ───

  editor.onDidChangeModelContent((e) => {
    if (!on) return;
    const model = editor.getModel()!;
    if (folds.length > 0) {
      const keep: Fold[] = [];
      for (const f of folds) {
        const range = e.isFlush ? null : model.getDecorationRange(f.id);
        const touched = range && e.changes.some((c) => c.range.startLineNumber <= range.endLineNumber && c.range.startLineNumber + c.text.split('\n').length > range.startLineNumber);
        // 접은 곳을 고쳐 짝이 달라졌으면 편다.
        if (range && !range.isEmpty() && (!touched || glance(model, range.startLineNumber) === range.endLineNumber)) keep.push({ id: f.id, start: range.startLineNumber, end: range.endLineNumber });
        else model.deltaDecorations([f.id], []);
      }
      folds = keep;
      draw();
    } else point();
  });
  // 찾기 · 줄 이동으로 커서가 숨은 줄에 가면 편다.
  editor.onDidChangeCursorSelection(() => {
    if (folds.length === 0) return;
    const lines = (editor.getSelections() ?? []).flatMap((s) => [s.startLineNumber, s.endLineNumber]);
    drop((f) => lines.some((l) => l > f.start && l <= (lastText(f.end) === null ? f.end - 1 : f.end)));
  });
  editor.onDidChangeModel(() => {
    if (attaching) return;
    // 아주 긴 줄을 보이려고 다시 붙였다(setup.ts showMoreOnClick).
    folds = [];
    full = false;
    hovered = null;
  });
  const host = editor.getContainerDomNode();
  host.addEventListener('pointerdown', press, true);
  editor.onDidDispose(() => host.removeEventListener('pointerdown', press, true));

  return {
    enable(next) {
      if (next === on) return;
      on = next;
      if (on) return;
      hover(null);
      drop(() => true);
    },
    folded: () => folds.map(({ start, end }) => ({ start, end })),
    fold(list) {
      for (const { start, end } of list) add(start, end);
    },
  };
}
