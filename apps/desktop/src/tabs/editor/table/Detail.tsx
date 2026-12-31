// 행 상세: JSONL 한 줄 전체를 펼쳐 보인다(목업 17 '행 상세를 연 모습'). 보이는 만큼만 그리고, 묶음은 펼 때 읽는다. 아주 긴 글은 토막으로 나눈다.
import { createEffect, createMemo, createSignal, on, Show } from 'solid-js';
import { t } from '../../../i18n';
import { Chevron } from '../../../ui/chevron';
import { Icon } from '../../../ui/icons';
import { Measured, Virtual } from '../../../ui/virtual';
import { Items, LIST, NUMBER, OBJECT, readItems, STRING, unquote, type Kind } from './cells';
import type { Row } from './row';

/** 처음부터 펴 두는 깊이와, 그렇게 편 줄의 수. 넘으면 접힌 채로 둔다(눌러 편다). */
const OPEN_DEPTH = 3;
const OPEN_LINES = 5000;
/** 글 한 토막의 길이. */
const PIECE = 8000;

interface Line {
  path: string;
  depth: number;
  name: string | null;
  /** 목록의 값이면 자리 번호다. */
  place: number | null;
  kind: Kind;
  text: string;
  /** 묶음을 폈는가. 묶음이 아니거나 비었으면 null이다. */
  open: boolean | null;
}

/** 긴 글을 토막으로 나눈다. 줄바꿈이나 빈칸에서 끊고, 두 글자로 이루어진 문자의 가운데는 자르지 않는다. */
function pieces(text: string): string[] {
  const out: string[] = [];
  let at = 0;
  while (text.length - at > PIECE * 1.5) {
    const near = Math.max(text.lastIndexOf('\n', at + PIECE), text.lastIndexOf(' ', at + PIECE)) + 1;
    let end = near > at + PIECE / 2 ? near : at + PIECE;
    if ((text.charCodeAt(end) & 0xfc00) === 0xdc00) end--;
    out.push(text.slice(at, end));
    at = end;
  }
  out.push(text.slice(at));
  return out;
}

function linesOf(row: Row, toggled: ReadonlySet<string>): Line[] {
  const { text } = row;
  if (row.bad) return pieces(text).map((p) => ({ path: '', depth: 0, name: null, place: null, kind: 0, text: p, open: null }));
  const out: Line[] = [];
  const add = (from: number, to: number, kind: Kind, at: Pick<Line, 'path' | 'depth' | 'name' | 'place'>) => {
    if (kind !== OBJECT && kind !== LIST) {
      const parts = kind === STRING ? pieces(`"${unquote(text, from, to)}"`) : [text.slice(from, to)];
      parts.forEach((p, i) => out.push({ ...at, ...(i && { name: null, place: null }), kind, text: p, open: null }));
      return;
    }
    const items = new Items();
    readItems(text, from, items);
    const open = items.count === 0 ? null : (at.depth < OPEN_DEPTH && out.length < OPEN_LINES) !== toggled.has(at.path);
    out.push({ ...at, kind, text: kind === LIST ? `[ ${items.count} ]` : `{ ${items.count} }`, open });
    if (!open) return;
    for (let i = 0; i < items.count; i++) {
      const name = items.nameFrom[i] >= 0 ? unquote(text, items.nameFrom[i], items.nameTo[i]) : null;
      add(items.from[i], items.to[i], items.kind[i], { path: `${at.path}\0${name ?? i}`, depth: at.depth + 1, name, place: name === null ? i : null });
    }
  };
  if (row.kind > 0) add(text.search(/\S/), text.trimEnd().length, row.kind, { path: '', depth: 0, name: null, place: null });
  return out;
}

const TONE: Record<Kind, string> = { [STRING]: 's', [NUMBER]: 'n', [OBJECT]: 'o', [LIST]: 'o', 0: 'bad' };

export function Detail(props: { row: Row; lineHeight: number; onStep: (by: 1 | -1) => void; onClose: () => void }) {
  const [box, setBox] = createSignal<HTMLElement>();
  const [toggled, setToggled] = createSignal<ReadonlySet<string>>(new Set());
  const text = createMemo(() => props.row, undefined, { equals: (a, b) => a.text === b.text && a.line === b.line });
  const lines = createMemo(() => linesOf(text(), toggled()));
  const layout = createMemo(() => new Measured(lines().length, (i) => props.lineHeight * Math.max(1, Math.ceil(lines()[i].text.length / 40))));
  const toggle = (path: string) => {
    const next = new Set(toggled());
    if (!next.delete(path)) next.add(path);
    setToggled(next);
  };
  createEffect(on(() => text().line, () => box()?.scrollTo(0, 0), { defer: true }));

  return (
    <div class="tb-side" data-probe="tab.editor.table.detail">
      <div class="tb-side-head">
        <span>{t('editor.table.line', [text().line.toLocaleString()])}</span>
        <span class="sp" />
        <button type="button" class="ib" title={t('editor.table.previous')} aria-label={t('editor.table.previous')} onClick={() => props.onStep(-1)}>
          <Chevron dir="up" kind="dropdown" />
        </button>
        <button type="button" class="ib" title={t('editor.table.next')} aria-label={t('editor.table.next')} onClick={() => props.onStep(1)}>
          <Chevron dir="down" kind="dropdown" />
        </button>
        <button type="button" class="ib" title={t('editor.find.close')} aria-label={t('editor.find.close')} onClick={() => props.onClose()}>
          <Icon name="x" size={14} />
        </button>
      </div>
      <div class="tb-tree" ref={setBox}>
        <Show when={box()} keyed>
          {(el) => (
            <Virtual scroller={el} layout={layout()} whole={false} measure={(i, height) => layout().set(i, height)}>
              {(i) => {
                // 줄 수가 줄어드는 순간에도 앞의 줄을 한 번 더 부를 수 있다.
                const line = createMemo(() => lines()[i] ?? { path: '', depth: 0, name: null, place: null, kind: 0, text: '', open: null });
                return (
                  <div class="tb-node" style={{ '--d': line().depth }}>
                    <Show when={line().open !== null}>
                      <span class="tb-fold" onClick={() => toggle(line().path)}>
                        <Chevron dir={line().open ? 'down' : 'right'} kind="toggle" />
                      </span>
                    </Show>
                    <Show when={line().place !== null}>
                      <span class="o place">{line().place}</span>
                    </Show>
                    <Show when={line().name !== null}>
                      <span class="k">{line().name}</span>
                    </Show>
                    <span class={`v ${TONE[line().kind] ?? 'b'}`}>{line().text}</span>
                  </div>
                );
              }}
            </Virtual>
          )}
        </Show>
      </div>
    </div>
  );
}
