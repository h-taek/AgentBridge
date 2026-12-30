// VS Code에도 Shiki에도 문법이 없는 언어. 주석 · 문자열 · 숫자 · 예약어만 가리는 TextMate 문법을 표에서 만든다.
import type { LanguageRegistration } from '@shikijs/primitive';

interface Spec {
  /** 예약어(빈칸으로 나눈다). */
  words?: string;
  /** 줄 끝까지가 주석인 시작 표시(정규식). */
  line?: string;
  /** 묶음 주석의 시작과 끝(정규식). */
  block?: [string, string];
  /** 문자열 따옴표. 기본은 큰따옴표와 작은따옴표다. */
  quotes?: string;
  /** 대소문자를 가리지 않는다. */
  loose?: boolean;
  /** 앞서 보는 규칙: [정규식, 색 이름]. */
  rules?: [string, string][];
}

const C_LINE = '//';
const C_BLOCK: [string, string] = ['/\\*', '\\*/'];

const SPECS = {
  // .gitignore 같은 무시 목록(VS Code 'Ignore' 언어): # 주석과 줄 앞 ! 부정만 색을 넣는다.
  ignore: { quotes: '', rules: [['^\\s*#.*$', 'comment.line'], ['^!', 'keyword.control']] },
  asn1: { line: '--', words: 'ABSENT ALL ANY APPLICATION AUTOMATIC BEGIN BIT BOOLEAN BY CHOICE CLASS COMPONENTS DEFAULT DEFINED DEFINITIONS END ENUMERATED EXPLICIT EXPORTS EXTENSIBILITY EXTERNAL FALSE FROM IDENTIFIER IMPLICIT IMPLIED IMPORTS INCLUDES INTEGER MACRO MIN MAX NULL OBJECT OCTET OF OPTIONAL PRESENT PRIVATE REAL SEQUENCE SET SIZE STRING TAGS TRUE UNION UNIVERSAL WITH' },
  brainfuck: { quotes: '', rules: [['[^-+<>.,\\[\\]\\s]+', 'comment.block'], ['[\\[\\]]', 'keyword.control'], ['[-+]', 'constant.numeric'], ['[<>]', 'variable.other'], ['[.,]', 'string.unquoted']] },
  dylan: { line: C_LINE, block: C_BLOCK, words: 'above abstract afterwards below begin block by case class cleanup concrete constant create define domain each-subclass else elseif end exception exclude export finally for from function generic handler if import in inherited instance interface keyword let library local macro method module open otherwise primary rename sealed select sideways signal singleton slot then to unless until use variable virtual when while' },
  ecl: { line: C_LINE, block: C_BLOCK, loose: true, words: 'and any as begin boolean counter dataset decimal default distribute else elseif embed end endembed endmacro enum export extend false feature for forward from function group hash if import in integer interface join keyed left like limit macro map module nolocal not of opt or output project real record return right self service set shared skip sort string table transform true type unicode unsigned virtual when where with within' },
  eiffel: { line: '--', words: 'across agent alias all and as assign attached attribute check class convert create Current debug deferred detachable do else elseif end ensure expanded export external False feature from frozen if implies inherit inspect invariant like local loop not note obsolete old once only or Precursor redefine rename require rescue Result retry select separate then True undefine until variant Void when xor' },
  factor: { line: '!', words: 'USING: USE: IN: FROM: EXCLUDE: RENAME: SYMBOL: SYMBOLS: CONSTANT: GENERIC: MACRO: MEMO: TUPLE: UNION: PREDICATE: MIXIN: INSTANCE: HELP: ARTICLE: SINGLETON: SLOT: DEFER: MAIN: f t inline recursive foldable flushable', rules: [['^:{1,2}\\s+\\S+', 'entity.name.function']] },
  forth: { line: '\\\\(?=\\s|$)', block: ['\\((?=\\s)', '\\)'], quotes: '', loose: true, words: 'again allot begin case constant create do does> dup drop else emit endcase endof exit fetch if immediate include key leave loop +loop not of or over postpone recurse repeat rot store swap then to type until value variable while xor', rules: [['(?i)(?:^|\\s)[.scz]*"\\s[^"]*"', 'string.quoted'], [':\\s+\\S+', 'entity.name.function']] },
  idl: { line: ';', loose: true, words: 'and begin break case common compile_opt continue do else end endcase endelse endfor endforeach endif endrep endswitch endwhile eq for foreach forward_function function ge goto gt if inherits le lt mod ne not of on_ioerror or pro repeat return switch then until while xor' },
  mail: { quotes: '', rules: [['^-----(BEGIN|END) [^-]+-----$', 'keyword.control'], ['^(From )(.*)$', 'keyword.control'], ['^[A-Za-z][A-Za-z0-9-]*:(?=\\s|$)', 'variable.other'], ['^>.*$', 'comment.line'], ['<[^<>\\s]+@[^<>\\s]+>', 'string.unquoted'], ['^=[A-Za-z0-9+/]{4}$', 'constant.numeric']] },
  mirc: { line: '^\\s*;', block: ['^\\s*/\\*', '\\*/'], quotes: '', loose: true, words: 'alias break continue dialog else elseif goto halt haltdef if menu off on raw return unset set var inc dec echo msg notice join part quit while', rules: [['%[^\\s,)]+', 'variable.other'], ['\\$[\\w?!]+', 'entity.name.function']] },
  modelica: { line: C_LINE, block: C_BLOCK, words: 'algorithm and annotation assert block break class connect connector constant constrainedby der discrete each else elseif elsewhen encapsulated end enumeration equation expandable extends external false final flow for function if import impure in initial inner input loop model not operator or outer output package parameter partial protected public pure record redeclare replaceable return stream then true type when while within Boolean Integer Real String' },
  mscgen: { line: '#|//', block: C_BLOCK, words: 'msc xu msgenny hscale width arcgradient wordwraparcs label idurl id url linecolor textcolor textbgcolor arclinecolor arctextcolor arctextbgcolor arcskip activation deactivation note abox rbox box alt else opt break par seq strict neg critical ignore consider assert loop ref exc', rules: [['[-=<>:.*~x]{2,}', 'keyword.control']] },
  mumps: { line: ';', quotes: '"', loose: true, words: 'break close do else for goto halt hang if job kill lock merge new open quit read set tcommit trollback tstart use view write xecute b c d e f g h i j k l m n o q r s u v w x', rules: [['\\$\\$?[A-Za-z%][A-Za-z0-9]*', 'entity.name.function'], ['\\^[A-Za-z%][A-Za-z0-9]*', 'variable.other'], ['^[A-Za-z%][A-Za-z0-9]*', 'entity.name.function']] },
  oz: { line: '%', block: C_BLOCK, words: 'andthen at attr case catch choice class cond declare define dis div do else elsecase elseif end export fail false feat finally for from fun functor if import in local lock meth mod not of or orelse proc prop raise require self skip then thread true try unit' },
  pig: { line: '--', block: C_BLOCK, loose: true, words: 'all and any arrange as asc bag boolean by bytearray cache cast cat cd chararray cogroup copyfromlocal copytolocal cp cross datetime declare default define desc describe distinct double du dump eval exec explain filter flatten float foreach full generate group help if illustrate import inner input int into is join kill left limit load long ls map matches mkdir mv not null onschema or order outer output parallel partition pig pwd quit register right rm rmf rollup run sample set ship split stderr stdin stdout store stream through tuple union using void' },
  q: { line: '(?:^|\\s)/', quotes: '"', words: 'select exec update delete insert upsert from where by abs aj all and any asc asof attr avg avgs bin ceiling cols cor cos count cross csv cut deltas desc dev differ distinct div do each ej enlist eval except exit exp fby fills first fkeys flip floor get group gtime hclose hcount hdel hopen hsym iasc idesc if ij in inter inv key keys last like lj load log lower lsq ltime ltrim mavg max maxs mcount md5 mdev med meta min mins mmax mmin mmu mod msum neg next not null or over parse peach pj prd prds prev rand rank ratios raze read0 read1 reciprocal reverse rload rotate rsave rtrim save scan set show signum sin sqrt ss ssr string sublist sum sums sv system tables tan til trim type uj ungroup union upper value var view views vs while within wj wsum xasc xbar xcol xcols xdesc xexp xgroup xkey xlog xprev xrank', rules: [['`[\\w.:/]*', 'string.unquoted']] },
  rpmspec: { line: '^\\s*#', words: 'if else endif fi then', rules: [['^%(?:package|description|prep|build|install|check|clean|files|changelog|pre|post|preun|postun|trigger\\w*)\\b', 'keyword.control'], ['^[A-Za-z][\\w()]*:', 'variable.other'], ['%\\{[^}]*\\}|%\\w+', 'entity.name.function'], ['^\\*.*$', 'constant.numeric']] },
  sieve: { line: '#', block: C_BLOCK, quotes: '"', words: 'if elsif else stop require keep discard fileinto redirect reject true false not allof anyof address envelope exists header size', rules: [[':\\w+', 'variable.other']] },
  squirrel: { line: '//|#', block: C_BLOCK, words: 'base break case catch class clone const constructor continue default delete else enum extends false for foreach function if in instanceof local null resume return static switch this throw true try typeof while yield' },
  textile: { quotes: '', rules: [['^h[1-6][^\\s.]*\\.\\s.*$', 'markup.heading'], ['^(?:p|bq|bc|pre|fn\\d+|notextile|table)[^\\s.]*\\.{1,2}(?=\\s)', 'keyword.control'], ['^[*#]+(?=\\s)', 'keyword.control'], ['\\*[^*\\s][^*]*\\*', 'markup.bold'], ['\\b_[^_\\s][^_]*_\\b', 'markup.italic'], ['@[^@]+@', 'string.unquoted'], ['"[^"]+":\\S+', 'string.unquoted'], ['^\\|.*\\|$', 'variable.other']] },
  troff: { line: "^[.']\\\\\"|\\\\\"", quotes: '"', rules: [["^[.'](?:SH|SS|TH|Sh|Ss|Dt|Dd|Os)\\b.*$", 'markup.heading'], ["^[.']\\s*[A-Za-z]+", 'keyword.control'], ['\\\\(?:f[A-Z]|f\\([A-Z]{2}|\\([a-z]{2}|\\*.|n.|.)', 'variable.other']] },
  ttcn: { line: C_LINE, block: C_BLOCK, words: 'activate address alive all alt altstep and any anytype apply bitstring boolean break call case charstring check clear complement component connect const continue control create deactivate default display disconnect do done else encode enumerated error except exception execute expect extends extension external fail false float for friend from function getverdict goto group halt hexstring if import in inconc inout integer interleave kill killed label language length log map match message mixed mod modifies module modulepar mtc none not null objid octetstring of on optional or out override param pass pattern permutation port procedure raise read receive record rem repeat reply return running runs select self send set setverdict signature start stop subset superset system template testcase timeout timer to trigger true type union universal unmap value valueof var variant verdicttype while with xor', quotes: '"' },
  velocity: { line: '##', block: ['#\\*', '\\*#'], rules: [['#\\{?(?:set|if|elseif|else|end|foreach|include|parse|macro|stop|break|evaluate|define)\\}?', 'keyword.control'], ['\\$!?\\{?[A-Za-z_][\\w.-]*\\}?', 'variable.other'], ['</?[A-Za-z][\\w-]*', 'entity.name.tag']] },
  webidl: { line: C_LINE, block: C_BLOCK, quotes: '"', words: 'any async attribute boolean byte callback const constructor deleter dictionary double enum exception false float getter implements includes inherit Infinity interface iterable legacycaller long maplike mixin namespace NaN null object octet optional or partial Promise readonly record required sequence serializer setlike setter short static stringifier true typedef undefined unrestricted unsigned void ArrayBuffer DataView DOMString USVString ByteString' },
  xquery: { block: ['\\(:', ':\\)'], words: 'ancestor and as ascending at attribute base-uri boundary-space by case cast castable catch child collation comment construction copy copy-namespaces count declare default delete descendant descending div document element else empty empty-sequence encoding end eq every except external first following for function ge greatest group gt idiv if import in inherit insert instance intersect into is item last lax le least let lt mod modify module namespace ne node nodes of option or order ordered ordering parent preceding preserve processing-instruction rename replace return satisfies schema self some stable start strict strip switch text then to treat try typeswitch union unordered validate value variable version when where window with xquery', rules: [['\\$[\\w:.-]+', 'variable.other'], ['</?[A-Za-z][\\w:.-]*', 'entity.name.tag']] },
  yacas: { line: C_LINE, block: C_BLOCK, quotes: '"', words: 'And Assert BackQuote D Defun Deriv Do Else Factor For ForEach FromFile FromString Function Hold If Integrate InverseTaylor Let Limit LocalSymbols Macro MacroRule MacroRulePattern NIntegrate Not Or Rule RulePattern Subst TD TExplicitSum TSum Taylor Taylor1 Taylor2 Taylor3 ToFile ToStdout ToString TraceRule Until While' },
} satisfies Record<string, Spec>;

export type SimpleName = keyof typeof SPECS;

const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&');

export function simpleGrammar(name: SimpleName): LanguageRegistration {
  const { words, line, block, quotes = '"\'', loose, rules = [] }: Spec = SPECS[name];
  const flag = loose ? '(?i)' : '';
  return {
    name,
    scopeName: `source.ergane-${name}`,
    repository: {},
    patterns: [
      ...(block ? [{ name: 'comment.block', begin: block[0], end: block[1] }] : []),
      ...(line ? [{ name: 'comment.line', match: `(?:${line}).*$` }] : []),
      ...rules.map(([match, scope]) => ({ name: scope, match })),
      ...[...quotes].map((q) => ({ name: 'string.quoted', begin: q, end: `${q}|$`, patterns: [{ name: 'constant.character.escape', match: '\\\\.' }] })),
      ...(words ? [{ name: 'keyword.control', match: `${flag}(?<![\\w-])(?:${words.split(' ').sort((a, b) => b.length - a.length).map(escape).join('|')})(?![\\w-])` }] : []),
      ...(name === 'ignore' || name === 'mail' || name === 'textile' ? [] : [{ name: 'constant.numeric', match: '(?<![\\w.])\\d+(?:\\.\\d+)?(?:[eE][-+]?\\d+)?\\b' }]),
    ],
  };
}
