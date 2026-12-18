// md 라이브 미리보기(옵시디언 방식). 문서는 md 원문 그대로 두고 보이는 것만 바꾼다: 커서가 없는 줄의 기호(#, **, `, [](), >)를
// 숨기고 제목·굵게·기울임·코드·링크·인용·목록을 꾸민다. 커서·선택이 걸친 줄은 원문 그대로 보여 고칠 수 있다.
import { syntaxTree } from '@codemirror/language';
import { RangeSetBuilder, type EditorState, type Extension } from '@codemirror/state';
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate, WidgetType } from '@codemirror/view';
import { call } from '../../invoke';
import { isExternalLink } from '../../ui/external';

/** md 파일인가(라이브 미리보기를 기본으로 켠다). */
export function isMarkdownFile(path: string): boolean {
  return /\.(md|markdown|mdx)$/i.test(path);
}

class BulletWidget extends WidgetType {
  override eq(): boolean {
    return true;
  }
  toDOM(): HTMLElement {
    const el = document.createElement('span');
    el.className = 'cm-lp-bullet';
    el.textContent = '•';
    return el;
  }
}

class RuleWidget extends WidgetType {
  override eq(): boolean {
    return true;
  }
  toDOM(): HTMLElement {
    const el = document.createElement('span');
    el.className = 'cm-lp-hr';
    return el;
  }
}

const hide = Decoration.replace({});
const bullet = Decoration.replace({ widget: new BulletWidget() });
const rule = Decoration.replace({ widget: new RuleWidget() });
const HEADINGS = ['ATXHeading1', 'ATXHeading2', 'ATXHeading3', 'ATXHeading4', 'ATXHeading5', 'ATXHeading6'];

/** 커서·선택이 걸친 줄 번호들. 이 줄들은 원문을 그대로 보인다. */
function activeLines(state: EditorState): Set<number> {
  const out = new Set<number>();
  for (const r of state.selection.ranges) {
    const a = state.doc.lineAt(r.from).number;
    const b = state.doc.lineAt(r.to).number;
    for (let n = a; n <= b; n++) out.add(n);
  }
  return out;
}

function build(view: EditorView, focused: boolean): DecorationSet {
  const { state } = view;
  const active = focused ? activeLines(state) : new Set<number>();
  const lineOf = (pos: number) => state.doc.lineAt(pos).number;
  const touches = (from: number, to: number) => {
    for (let n = lineOf(from); n <= lineOf(to); n++) if (active.has(n)) return true;
    return false;
  };
  // 줄 꾸밈(제목 크기·인용·코드 블록)과 글자 꾸밈을 모아 위치 순으로 넣는다.
  const marks: { from: number; to: number; deco: Decoration }[] = [];
  const lineClass = (from: number, to: number, cls: string) => {
    for (let n = lineOf(from); n <= lineOf(to); n++) {
      const line = state.doc.line(n);
      marks.push({ from: line.from, to: line.from, deco: Decoration.line({ class: cls }) });
    }
  };
  for (const { from, to } of view.visibleRanges) {
    syntaxTree(state).iterate({
      from,
      to,
      enter: (node): false | undefined => {
        const name = node.name;
        const h = HEADINGS.indexOf(name);
        if (h >= 0) {
          lineClass(node.from, node.to, `cm-lp-h cm-lp-h${h + 1}`);
          return undefined;
        }
        if (name === 'Blockquote') lineClass(node.from, node.to, 'cm-lp-quote');
        if (name === 'FencedCode' || name === 'CodeBlock') {
          lineClass(node.from, node.to, 'cm-lp-code');
          return false;
        }
        if (name === 'StrongEmphasis') marks.push({ from: node.from, to: node.to, deco: Decoration.mark({ class: 'cm-lp-strong' }) });
        if (name === 'Emphasis') marks.push({ from: node.from, to: node.to, deco: Decoration.mark({ class: 'cm-lp-em' }) });
        if (name === 'InlineCode') marks.push({ from: node.from, to: node.to, deco: Decoration.mark({ class: 'cm-lp-icode' }) });
        if (name === 'Link') {
          // 주소를 글자에 붙여 둔다. 누르면 그 주소를 연다(linkClicks).
          const url = node.node.getChild('URL');
          const href = url ? state.doc.sliceString(url.from, url.to) : '';
          marks.push({ from: node.from, to: node.to, deco: Decoration.mark({ class: 'cm-lp-link', attributes: href ? { 'data-href': href } : {} }) });
        }
        if (name === 'URL' && node.node.parent?.name !== 'Link') {
          marks.push({ from: node.from, to: node.to, deco: Decoration.mark({ class: 'cm-lp-link', attributes: { 'data-href': state.doc.sliceString(node.from, node.to) } }) });
        }
        if (name === 'Strikethrough') marks.push({ from: node.from, to: node.to, deco: Decoration.mark({ class: 'cm-lp-strike' }) });
        if (touches(node.from, node.to)) return undefined;
        if (name === 'HeaderMark') {
          // '# '의 뒤 칸까지 숨긴다.
          const end = state.doc.sliceString(node.to, node.to + 1) === ' ' ? node.to + 1 : node.to;
          marks.push({ from: node.from, to: end, deco: hide });
        } else if (name === 'EmphasisMark' || name === 'CodeMark' || name === 'StrikethroughMark') {
          marks.push({ from: node.from, to: node.to, deco: hide });
        } else if (name === 'LinkMark' || name === 'URL') {
          // 링크의 [ ] ( ) 와 주소를 숨기고 글자만 남긴다. 맨 주소(<https://…>, 자동 링크)는 그대로 둔다.
          if (node.node.parent?.name === 'Link') marks.push({ from: node.from, to: node.to, deco: hide });
        } else if (name === 'QuoteMark') {
          const end = state.doc.sliceString(node.to, node.to + 1) === ' ' ? node.to + 1 : node.to;
          marks.push({ from: node.from, to: end, deco: hide });
        } else if (name === 'ListMark') {
          const text = state.doc.sliceString(node.from, node.to);
          if (text === '-' || text === '*' || text === '+') marks.push({ from: node.from, to: node.to, deco: bullet });
        } else if (name === 'HorizontalRule') {
          marks.push({ from: node.from, to: node.to, deco: rule });
        }
        return undefined;
      },
    });
  }
  marks.sort((a, b) => a.from - b.from || a.deco.startSide - b.deco.startSide);
  const builder = new RangeSetBuilder<Decoration>();
  for (const m of marks) builder.add(m.from, m.to, m.deco);
  return builder.finish();
}

const plugin = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(view: EditorView) {
      this.decorations = build(view, view.hasFocus);
    }
    update(u: ViewUpdate) {
      if (u.docChanged || u.selectionSet || u.viewportChanged || u.focusChanged || syntaxTree(u.startState) !== syntaxTree(u.state)) {
        this.decorations = build(u.view, u.view.hasFocus);
      }
    }
  },
  { decorations: (v) => v.decorations },
);

const SANS = '-apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", "Pretendard", sans-serif';

// 문서처럼 읽히는 모양: 고정폭 대신 본문 글꼴, 줄 번호 없음, 넉넉한 줄 간격.
const theme = EditorView.theme({
  '.cm-content': { font: `14.5px/1.7 ${SANS}`, padding: '18px 0 40px', maxWidth: '860px' },
  '.cm-scroller': { fontFamily: SANS, lineHeight: '1.7' },
  '.cm-line': { padding: '0 28px' },
  '.cm-gutters': { display: 'none' },
  '.cm-activeLine': { backgroundColor: 'transparent' },
  '.cm-lp-h': { color: '#e6e6e6', fontWeight: '600' },
  '.cm-lp-h1': { fontSize: '1.75em', lineHeight: '1.35', paddingTop: '.5em' },
  '.cm-lp-h2': { fontSize: '1.45em', lineHeight: '1.4', paddingTop: '.45em' },
  '.cm-lp-h3': { fontSize: '1.22em', paddingTop: '.35em' },
  '.cm-lp-h4, .cm-lp-h5, .cm-lp-h6': { fontSize: '1.05em' },
  '.cm-lp-strong': { fontWeight: '700', color: '#e6e6e6' },
  '.cm-lp-em': { fontStyle: 'italic' },
  '.cm-lp-strike': { textDecoration: 'line-through', color: '#9d9d9d' },
  '.cm-lp-icode': { fontFamily: 'ui-monospace, "SF Mono", Menlo, monospace', fontSize: '.9em', backgroundColor: 'rgba(255,255,255,.07)', borderRadius: '4px', padding: '1px 4px' },
  '.cm-lp-link': { color: '#3794ff', textDecoration: 'none', cursor: 'pointer' },
  '.cm-lp-quote': { borderLeft: '3px solid #4b4b4b', paddingLeft: '14px !important', color: '#a8a8a8' },
  '.cm-lp-code': { fontFamily: 'ui-monospace, "SF Mono", Menlo, monospace', fontSize: '13px', backgroundColor: 'rgba(255,255,255,.04)' },
  '.cm-lp-bullet': { color: '#9d9d9d', padding: '0 .2em' },
  '.cm-lp-hr': { display: 'inline-block', width: '100%', borderTop: '1px solid #3c3c3c', verticalAlign: 'middle' },
});

/** 라이브 미리보기 확장. md 언어(문법 트리)가 함께 있어야 기호를 찾는다. */
/**
 * 링크 누르기. 링크 문법이 숨겨진 줄(그려진 링크)을 누르거나 ⌘를 누른 채 누르면 웹 주소·메일 주소를 시스템 브라우저로 연다
 * (옵시디언 라이브 미리보기·VS Code). 커서가 그 줄에 있어 문법이 보이는 동안의 그냥 누르기는 고치기 위한 누르기다.
 */
const linkClicks = EditorView.domEventHandlers({
  mousedown(e, view) {
    if (e.button !== 0) return false;
    const el = (e.target as Element | null)?.closest?.('[data-href]');
    const href = el?.getAttribute('data-href');
    if (!el || !isExternalLink(href)) return false;
    const line = view.state.doc.lineAt(view.posAtDOM(el));
    const editing = view.hasFocus && view.state.selection.ranges.some((r) => r.from <= line.to && r.to >= line.from);
    if (editing && !e.metaKey) return false;
    e.preventDefault();
    void call<void>('browser_open_external', { url: href }).catch(() => undefined);
    return true;
  },
});

export function livePreview(): Extension {
  return [plugin, theme, linkClicks, EditorView.lineWrapping];
}
