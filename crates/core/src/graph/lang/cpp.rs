//! 문법이 읽지 못하는 C++의 꼴을 같은 길이의 읽히는 꼴로 바꾼다.

use std::sync::LazyLock;

use regex::Regex;

use super::{bare_code, without_directives, without_macros};

/// 다른 낱말 앞에 홀로 올 수 없는 자리의 매크로와 문법이 모르는 표기를 바꾼 원문. 바꿀 것이 없으면 `None`이다.
/// 부른 것인데 지운 매크로의 자리와 이름도 돌려준다.
pub(super) fn readable(src: &str) -> Option<(String, Vec<(usize, String)>)> {
    let mut now = src.to_owned();
    let mut names = Vec::new();
    // `MY_INLINE MY_CONSTEXPR int f()`처럼 겹쳐 적기도 한다.
    for _ in 0..3 {
        let Some(next) = once(&now, &mut names) else {
            break;
        };
        // 뒤의 매크로를 지워야 앞의 것도 매크로임이 드러나기도 한다(`MY_INLINE A() MY_NOEXCEPT : b(1) {`).
        now = without_macros(&next).into_owned();
    }
    (now != src).then_some((now, names))
}

fn once(src: &str, names: &mut Vec<(usize, String)>) -> Option<String> {
    let mut to = src.as_bytes().to_vec();
    let mut blank = |at: std::ops::Range<usize>, with: &str| {
        // `MY_CHECK_FMT(1, 2)`처럼 부르는 매크로는 지워도 이름을 남긴다.
        let name = src[at.clone()].split('(').next().unwrap_or("").trim_end();
        let word = |c: char| c.is_alphanumeric() || c == '_';
        if name.len() < at.len() && name.starts_with(char::is_uppercase) && name.chars().all(word) {
            names.push((at.start, name.to_owned()));
        }
        let with = with.bytes().chain(std::iter::repeat(b' '));
        for (b, w) in to[at].iter_mut().zip(with) {
            if *b != b'\n' && *b != b'\r' {
                *b = w;
            }
        }
    };
    let bare = bare_code(src);
    directives(src, &bare, &mut blank);
    let code = without_directives(&bare);
    static WORDS: LazyLock<[Regex; 28]> = LazyLock::new(|| {
        let ty = r"(?:(?:unsigned|signed|long|short|struct|enum|const)\s+)*([A-Za-z_][\w:]*)(?:<[^;{}()]*>(?:::\w+)?)?";
        let name = r"(?:[A-Za-z_]\w*(?:<[^;{}()<>]*>)?::)*~?[A-Za-z_]\w*";
        [
            // `const float * MY_RESTRICT x`
            r"[*&]\s*(?:const\s+)?([A-Z][A-Z0-9_]{2,})\s+([A-Za-z_]\w*)",
            // `f(MY_NOESCAPE const void* x)`, `f(_In_ HANDLE x)`, `f(__out char* x)`
            &format!(r"[(,]\s*((?:[A-Z][A-Z0-9]*_[A-Z0-9_]+|_[A-Za-z_]\w*)(?:\([^()]*\))?)\s+{ty}(?:\s*[*&]+\s*(?:const\s+)?|\s+)[A-Za-z_]\w*\s*[,)=\[]"),
            // `static MY_CONSTEXPR size_t n = 1;`, `MY_INLINE A<int> f(…)`
            &format!(r"(?:^|[;{{}}>:\]]|\b(?:static|inline|constexpr|virtual|explicit|friend|const|extern))\s*([A-Z][A-Z0-9]*_[A-Z0-9_]+)\s+{ty}(?:\s*[*&]+\s*|\s+)(?:{name}(?:\s*<[^;{{}}()]*>\s*\(|\s*[=;({{\[])|operator\b)"),
            // 밑줄이 없는 `FORCEINLINE T f(…)`. 뒤의 타입이 작은 글자를 담거나 한 글자여야 한다.
            &format!(r"(?:^|[;{{}}>:\]]|\b(?:static|inline|constexpr|virtual|friend|extern))\s*([A-Z][A-Z0-9]{{2,}})\s+(?:const\s+)?((?:[A-Za-z]\w*::)*(?:[A-Z]|[A-Z]\w*[a-z]\w*|[a-z]\w*))\b(?:<[^;{{}}()]*>)?(?:\s*[*&]+\s*|\s+){name}(?:\s*<[^;{{}}()]*>)?\s*\("),
            // `T __stdcall f()`
            r"\b(__?(?:stdcall|cdecl|fastcall|thiscall|vectorcall))\b()",
            // `__asm { mov eax, 1 }`
            r"\b(__?asm\s*\{[^{}]*\})()",
            // `MY_ENTRY(p, struct A, link)`
            r"[(,]\s*(struct|union)\s+()\w+\s*[,)]",
            // `__builtin_available(macos 10.15, *)`
            r"\b__builtin_available\(([^()]*)()\)",
            // `typedef char MY_ALIAS name;`
            r"\btypedef\s+[\w:\s]*?\w\s+([A-Z][A-Z0-9]*_[A-Z0-9_]+)\s+()\w+\s*;",
            // `LRESULT WINAPI f(int x)`
            r"\b[A-Z][A-Z0-9_]+(?:\s*[*&]+\s*|\s+)([A-Z][A-Z0-9_]+)\s+()(?:[A-Za-z_]\w*::)*[A-Za-z_]\w*\s*\(",
            // `typedef void (MY_CALL *Fn)(int);`
            r"\(\s*([A-Z][A-Z0-9_]{2,})()(?:\s*\*+|\s)\s*[A-Za-z_]\w*\s*\)\s*\(",
            // `R T::*f`. 멤버를 가리키는 것도 포인터다.
            r"((?:\b[A-Za-z_]\w*(?:<[^<>;(){}]*>)?::)+)()\*",
            // `(x->*f)(1)`
            r"[A-Za-z_)\]]\w*\s*(?:->|\.)(\*)()\s*[A-Za-z_]",
            // `new T *[n]`
            r"\bnew\s+(?:struct\s+)?[A-Za-z_][\w:]*(?:<[^<>;(){}]*>)?\s*(\*+)()\s*\[",
            // `class A MY_FINAL : public B {`
            r"\b(?:class|struct)\s+\w*[a-z]\w*(?:<[^;(){}]*>)?\s+([A-Z][A-Z0-9_]{2,})()\s*[:{]",
            r"\b(?:class|struct)\s+\w+(?:<[^;(){}]*>)?\s+([A-Z][A-Z0-9_]{2,})()\s*:\s*(?:public|private|protected|virtual)\b",
            // `f(typename T::key_type(1))`
            r"(?:[(,=]|\breturn\b)\s*(typename)\s+()(?:[A-Za-z_]\w*(?:<[^;(){}<>]*>)?::)+[A-Za-z_]\w*(?:<[^;(){}<>]*>)?[({]",
            // `using typename Base::iterator;`
            r"\busing\s+(typename)\s+()",
            // `extern "C" MY_API T *f()`
            r#"\bextern\s+"[^"\n]*"\s+([A-Z][A-Z0-9_]{2,})\s+()(?:const\s+)?[A-Za-z_][\w:]*(?:\s*[*&]+\s*|\s+)[A-Za-z_]\w*\s*\("#,
            // `MY_API extern T x;`
            r"\b([A-Z][A-Z0-9_]{2,})\s+()extern\b",
            // `MY_INLINE MY_COLD T f()`
            r"(?:^|[;{}>:\]])\s*([A-Z][A-Z0-9]*_[A-Z0-9_]+)\s+()[A-Z][A-Z0-9]*_[A-Z0-9_]+\s+[A-Za-z_]",
            // `__host__ T f()`
            r"(?:^|[;{}>:\]])\s*(__[a-z]\w*__)\s+()[A-Za-z_]",
            // `T* my_nonnull f()`. `*` 뒤에는 이름이 하나만 온다.
            r"[\w>]\s*[*&]\s*([a-z_]\w*)\s+()[A-Za-z_]\w*\s*[,;)=(]",
            // `int8_t i8 MY_VECTOR(16);`
            r"[\w>*&]\s+[A-Za-z_]\w*\s+([A-Z][A-Z0-9]*_[A-Z0-9_]+\([^(){};]*\))()\s*;",
            // `int xs[4] __attribute__((aligned(8))) = {`
            r"\]\s*(__attribute__\s*\(\((?:[^(){};]|\([^(){};]*\))*\)\))()\s*[=;]",
            // `template <class T, class P = const T*>`
            r"[<,]\s*(?:class|typename)\s+\w+\s*=\s*(const)\s+()[A-Za-z_]",
            // `struct my_aligned A {`
            r"\b(?:class|struct)\s+([a-z_]\w*)\s+()\w*[a-z]\w*\s*(?::\s*(?:public|private|protected|virtual)\b|\{[ \t]*\r?\n)",
            // `MY_REBIND(const noexcept);`
            r"\b[A-Z][A-Z0-9_]+\(\s*((?:const|volatile|noexcept|&|\s)+)()\)",
        ]
        .map(|r| Regex::new(r).expect("정규식이 맞다"))
    });
    for re in WORDS.iter() {
        for c in re.captures_iter(&code) {
            let next = c.get(2).map_or("", |m| m.as_str());
            // `MY_TYPE const x`의 `MY_TYPE`은 타입이고, `MY_LOG return x;`의 뒤는 타입이 아니다.
            let word = matches!(
                next,
                "const"
                    | "volatile"
                    | "and"
                    | "or"
                    | "xor"
                    | "return"
                    | "delete"
                    | "new"
                    | "else"
                    | "case"
                    | "goto"
                    | "throw"
                    | "using"
                    | "namespace"
                    | "operator"
                    | "co_return"
                    | "co_await"
                    | "co_yield"
            );
            let first = c.get(1).map_or("", |m| m.as_str());
            let word = word || is_word(first) && !matches!(first, "typename" | "const");
            if let Some(m) = c.get(1).filter(|_| !word) {
                blank(m.range(), "");
            }
        }
    }
    let mut tests = Vec::new();
    after_params(&code, &mut blank);
    alone(&code, &mut blank);
    // `-> decltype(a.f(), T())`. 타입은 쉼표 뒤의 것이다.
    static TYPED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"->\s*decltype\s*\(").expect("정규식이 맞다"));
    for m in TYPED.find_iter(&code) {
        let (mut depth, mut last) = (1, None);
        for (i, c) in code[m.end()..].char_indices() {
            match c {
                '(' | '<' | '[' | '{' => depth += 1,
                '>' if code[..m.end() + i].ends_with('-') => {}
                ')' | '>' | ']' | '}' => depth -= 1,
                ',' if depth == 1 => last = Some(i + 1),
                ';' => break,
                _ => {}
            }
            if depth == 0 {
                break;
            }
        }
        if let Some(i) = last {
            blank(m.end()..m.end() + i, "");
        }
    }
    // `MY_ASSIGN_OR_RETURN(auto x, f());` → `auto x =*f();`
    let mut at = 0;
    while let Some(c) = ASSIGNS.captures_at(&code, at) {
        let (Some(head), Some(comma), Some(end)) = (c.get(1), c.get(2), c.get(3)) else {
            break;
        };
        blank(head.range(), "");
        let with = if comma.len() > 1 { "=*" } else { "=" };
        blank(comma.range(), with);
        blank(end.range(), "");
        let name = head.as_str().trim_end_matches('(');
        tests.push((head.start(), name.to_owned()));
        at = end.start();
    }
    // `if MY_UNLIKELY(x) {`. 매크로가 괄호까지 내놓는다.
    static TESTS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:if|while|switch)\s+(?:constexpr\s+)?([A-Za-z_]\w*)\s*\(")
            .expect("정규식이 맞다")
    });
    for m in TESTS.captures_iter(&code).filter_map(|c| c.get(1)) {
        if !matches!(m.as_str(), "constexpr" | "consteval" | "not") {
            tests.push((m.start(), m.as_str().to_owned()));
            blank(m.range(), "");
        }
    }
    // `template <class T, MY_ENABLE_IF(T)>`. 값을 받는 자리로 바꾼다.
    static HEADS: LazyLock<Regex> = LazyLock::new(|| {
        let nested = r"(?:[^(){};]|\((?:[^(){};]|\([^(){};]*\))*\))*";
        Regex::new(&format!(
            r"\btemplate\s*<[^;{{}}()]*?[<,]\s*([A-Z][A-Z0-9_]{{4,}}\({nested}\))\s*[>,]"
        ))
        .expect("정규식이 맞다")
    });
    for m in HEADS.captures_iter(&code).filter_map(|c| c.get(1)) {
        blank(m.range(), "int=0");
    }
    // `MY_FLAG(bool, name, false)`. 매크로에 넘긴 타입을 이름으로 읽게 한다.
    static TYPES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b[A-Z][A-Z0-9_]+\(\s*(bool|int|char|short|long|float|double|unsigned)\s*,")
            .expect("정규식이 맞다")
    });
    for m in TYPES.captures_iter(&code).filter_map(|c| c.get(1)) {
        blank(m.range(), &m.as_str().to_uppercase());
    }
    // `f(A a = {})`. 문법은 기본값에 중괄호를 읽지 못한다.
    static EMPTY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[(,]\s*(?:const\s+)?[A-Za-z_][\w:]*(?:<[^;(){}]*>)?(?:\s*[*&]+\s*|\s+)[A-Za-z_]\w*\s*=\s*(\{[^{};]*\})\s*[,)]")
            .expect("정규식이 맞다")
    });
    for m in EMPTY.captures_iter(&code).filter_map(|c| c.get(1)) {
        blank(m.range(), "0");
    }
    // `f(A a = B{0})`
    static MADE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"[\w&*>]\s+[A-Za-z_]\w*\s*=\s*[A-Za-z_][\w:]*(?:<[^;(){}]*>)?(\{([^{}();]*)\})\s*[,)]",
        )
        .expect("정규식이 맞다")
    });
    for c in MADE.captures_iter(&code) {
        if let (Some(m), Some(inner)) = (c.get(1), c.get(2)) {
            blank(m.range(), &format!("({})", inner.as_str()));
        }
    }
    // `"%" PRIu64 "\n"`
    static TEXTS: LazyLock<[Regex; 3]> = LazyLock::new(|| {
        [
            r#""\s*([A-Z]\w*)\s*""#,
            r#""\s+([A-Z][A-Z0-9_]+)\s*[,);]"#,
            r#"[(,=]\s*([A-Z][A-Z0-9_]+)\s+""#,
        ]
        .map(|r| Regex::new(r).expect("정규식이 맞다"))
    });
    for re in TEXTS.iter() {
        for m in re.captures_iter(&code).filter_map(|c| c.get(1)) {
            blank(m.range(), "");
        }
    }
    names.extend(tests);
    let to = String::from_utf8(to).ok()?;
    (to != src).then_some(to)
}

/// `MY_ASSIGN_OR_RETURN(auto x, f());`는 f()가 담은 것을 꺼내 x를 만든다.
static ASSIGNS: LazyLock<Regex> = LazyLock::new(|| {
    let nested = r"(?:[^(){};]|\((?:[^();]|\([^();]*\))*\)|\{[^{};]*\})*";
    Regex::new(&format!(
        r"[;{{}})]\s*([A-Z][A-Z0-9_]*ASSIGN[A-Z0-9_]*\()\s*(?:const\s+)?[A-Za-z_][\w:]*(?:<[^;(){{}}]*>)?(?:\s*[*&]+\s*|\s+)[A-Za-z_]\w*(,\s?){nested}(\))\s*;"
    ))
    .expect("정규식이 맞다")
});

/// 문법 오류가 없어도 고쳐 읽어야 하는가. `MY_ASSIGN(auto x, f());`는 함수를 부르는 것으로 읽힌다.
pub(super) fn assigns(src: &str) -> bool {
    src.contains("ASSIGN") && ASSIGNS.is_match(src)
}

/// 매크로가 아닌 C++의 낱말인가.
fn is_word(s: &str) -> bool {
    matches!(
        s,
        "const"
            | "volatile"
            | "operator"
            | "new"
            | "delete"
            | "sizeof"
            | "alignof"
            | "typeid"
            | "throw"
            | "return"
            | "this"
            | "and"
            | "or"
            | "xor"
            | "not"
            | "bitand"
            | "bitor"
            | "else"
            | "co_await"
            | "co_yield"
            | "co_return"
            | "typename"
            | "template"
            | "final"
            | "class"
            | "struct"
            | "enum"
            | "union"
            | "unsigned"
            | "signed"
            | "long"
            | "short"
            | "__extension__"
            | "__func__"
    )
}

/// 지시문의 조건에 적은 `and`, `(<bit>)`, `("-Wall")`.
fn directives(src: &str, bare: &str, blank: &mut impl FnMut(std::ops::Range<usize>, &str)) {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\b(and|or|not)\b|\(\s*(<[^>\n]*>|"[^"\n]*")\s*\)"#).expect("정규식이 맞다")
    });
    let mut at = 0;
    for (line, plain) in src.split_inclusive('\n').zip(bare.split_inclusive('\n')) {
        let word = plain.trim_start().strip_prefix('#').map(str::trim_start);
        if word.is_some_and(|w| w.starts_with("if") || w.starts_with("elif")) {
            for c in WORDS.captures_iter(line) {
                if let Some(m) = c.get(1) {
                    let with = match m.as_str() {
                        "and" => "&&",
                        "or" => "||",
                        _ => "!",
                    };
                    blank(at + m.start()..at + m.end(), with);
                } else if let Some(m) = c.get(2) {
                    blank(at + m.start()..at + m.end(), "0");
                }
            }
        }
        at += line.len();
    }
}

/// `;` 없이 한 줄에 적어 부른 매크로(`EXPECT_EQ(a, b)`). 다음 줄의 들여 쓴 빈칸에 `;`를 넣는다.
fn alone(code: &str, blank: &mut impl FnMut(std::ops::Range<usize>, &str)) {
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        let nested = r"(?:[^(){};]|\((?:[^(){};]|\([^(){};]*\))*\))*";
        Regex::new(&format!(
            r"(?m)^[ \t]+[A-Z][A-Z0-9_]{{2,}}[a-z]?\({nested}\)[ \t]*\r?\n(?:[ \t]*\r?\n)*([ \t])"
        ))
        .expect("정규식이 맞다")
    });
    let (mut at, mut end) = (0, 0);
    while let Some(c) = LINE.captures_at(code, at) {
        let (Some(whole), Some(gap)) = (c.get(0), c.get(1)) else {
            break;
        };
        let before = code[..whole.start()].trim_end();
        let next = code[gap.start()..].trim_start();
        // 이어지는 식이나 몸통의 머리가 아니어야 한다.
        let goes = next.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '}' | '~'));
        if goes && (before.ends_with([';', '{', '}']) || end == before.len()) {
            blank(gap.range(), ";");
            end = code[..gap.start()].trim_end().len();
        }
        at = gap.start();
    }
    // `class A : public B { MY_BODY(A, B) };`
    static LAST: LazyLock<Regex> = LazyLock::new(|| {
        let nested = r"(?:[^(){};]|\((?:[^(){};]|\([^(){};]*\))*\))*";
        Regex::new(&format!(
            r"[{{;]\s*[A-Z][A-Z0-9_]{{2,}}\({nested}\)([ \t])[ \t]*\}}"
        ))
        .expect("정규식이 맞다")
    });
    for m in LAST.captures_iter(code).filter_map(|c| c.get(1)) {
        blank(m.range(), ";");
    }
}

/// 매개변수 목록과 몸통 사이의 매크로(`) MY_NOEXCEPT MY_OVERRIDE {`, `) MY_ATTR -> int`).
fn after_params(code: &str, blank: &mut impl FnMut(std::ops::Range<usize>, &str)) {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        let nested = r"(?:[^(){};]|\((?:[^(){};]|\([^(){};]*\))*\))*";
        Regex::new(&format!(
            r"\)\s*(?:(?:const|noexcept|override|final|mutable)\s+)*([A-Z][A-Z0-9]*_[A-Z0-9_]+(?:\({nested}\))?)\s*(?:(?:const|noexcept|override|final|mutable|[A-Z][A-Z0-9]*_[A-Z0-9_]+)\s*)*(?:->|=\s*(?:0|default|delete)\b|[{{;:])"
        ))
        .expect("정규식이 맞다")
    });
    for c in WORDS.captures_iter(code) {
        let whole = c.get_match();
        // `MY_CHECK(a) MY_TEST(f(b));`는 매크로를 잇달아 부른 것이다.
        let called = whole.as_str().ends_with(';') && {
            let line = whole.as_str().split(['(', ';']).next().unwrap_or("");
            let word = before_list(&code[..=whole.start()]).1;
            line.contains('\n') || word.len() > 1 && !word.contains(char::is_lowercase)
        };
        let params = !called && takes_params(&code[..=whole.start()]);
        if let Some(m) = c.get(1).filter(|_| params) {
            blank(m.range(), "");
        }
    }
}

/// `)`로 끝난 앞부분에서 그 짝 `(`의 앞과 거기에 붙은 낱말.
fn before_list(before: &str) -> (&str, &str) {
    let mut depth = 0;
    let open = before.char_indices().rev().find(|(_, c)| {
        depth += i32::from(*c == ')') - i32::from(*c == '(');
        depth == 0
    });
    let head = open.map_or("", |(i, _)| before[..i].trim_end());
    let word = head.rsplit(|c: char| !c.is_alphanumeric() && c != '_');
    (head, word.into_iter().next().unwrap_or(""))
}

/// `)`로 끝난 앞부분이 함수나 람다의 매개변수 목록인가. `(void*) x`와 `if (x)`의 괄호는 아니다.
pub(super) fn takes_params(before: &str) -> bool {
    let (head, word) = before_list(before);
    let not = matches!(
        word,
        "if" | "while"
            | "for"
            | "switch"
            | "constexpr"
            | "return"
            | "case"
            | "sizeof"
            | "else"
            | "throw"
            | "delete"
            | "co_return"
            | "co_await"
            | "co_yield"
    );
    if word.is_empty() {
        // 람다의 `[&](int x)`, 연산자의 `operator==(…)`, `operator()(…)`.
        let op = head.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '_');
        return head.ends_with(']') || op.ends_with("operator");
    }
    !not
}
