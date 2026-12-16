//! codex `config.toml`에서 `--model` 없이 띄울 때 쓰일 기본 모델을 읽는다(spec/02 4.9절). TOML 크레이트 없이 이 일에 필요한
//! 만큼만 읽는다: 표 머리, 점 찍은 키, 따옴표 키, 문자열(여러 줄 포함), 배열·인라인 표 건너뛰기. 읽다가 모양을 알 수
//! 없으면 모른다(`None`) — 호출자는 모른다를 `high`로 처리한다.

use std::collections::BTreeMap;

/// 값. 문자열이 아니면 모양만 건너뛰고 `Other`로 둔다(모델·프로필 이름에 쓸 수 없는 값이다).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Val {
    Str(String),
    Other,
}

#[derive(Default)]
struct Config {
    model: Option<Val>,
    profile: Option<Val>,
    /// `[profiles.<이름>]` 표(또는 점 찍은 키)가 있는 프로필과 그 `model`.
    profiles: BTreeMap<String, Option<Val>>,
    /// `profiles = { … }`처럼 프로필을 표 머리 밖으로 적어 안을 읽지 않았다.
    profiles_opaque: bool,
}

/// 기본 모델: 적용될 프로필(실제 기동 인자의 `--profile`/`-p`, 없으면 맨 위 `profile`)의 `[profiles.<이름>]`에 `model`이
/// 있으면 그것, 아니면 맨 위(첫 표 머리 앞)의 `model`. 프로필을 가릴 수 없거나(없는 프로필, 기동 인자의 `-c profile=…`,
/// 읽지 못한 모양) 값이 문자열이 아니면 없다.
pub fn default_model(toml: &str, launch_args: &[String]) -> Option<String> {
    let cfg = parse(toml)?;
    let profile = match launch_profile(launch_args) {
        LaunchProfile::Ambiguous => return None,
        LaunchProfile::Named(n) => Some(n),
        LaunchProfile::Unset => match &cfg.profile {
            None => None,
            Some(Val::Str(s)) => Some(s.clone()),
            Some(Val::Other) => return None,
        },
    };
    if let Some(name) = profile {
        if cfg.profiles_opaque {
            return None;
        }
        match cfg.profiles.get(&name)? {
            Some(Val::Str(m)) => return non_empty(m),
            Some(Val::Other) => return None,
            None => {}
        }
    }
    match cfg.model? {
        Val::Str(m) => non_empty(&m),
        Val::Other => None,
    }
}

/// 기동 인자가 고른 프로필 이름(`--profile`/`-p`). 가릴 수 없거나 고르지 않았으면 없다.
pub fn launch_profile_name(launch_args: &[String]) -> Option<String> {
    match launch_profile(launch_args) {
        LaunchProfile::Named(n) => Some(n),
        _ => None,
    }
}

/// 파일형 프로필(`~/.codex/<이름>.config.toml`)의 맨 위 `model`.
pub enum FileProfileModel {
    /// 파일에 `model`이 없다. 설정 파일의 값으로 넘어간다.
    Unset,
    Set(String),
    /// 읽지 못한 모양이거나 문자열이 아닌 값이다.
    Unknown,
}

pub fn file_profile_model(toml: &str) -> FileProfileModel {
    match parse(toml).map(|cfg| cfg.model) {
        Some(None) => FileProfileModel::Unset,
        Some(Some(Val::Str(m))) => {
            non_empty(&m).map_or(FileProfileModel::Unknown, FileProfileModel::Set)
        }
        _ => FileProfileModel::Unknown,
    }
}

fn non_empty(m: &str) -> Option<String> {
    let m = m.trim();
    (!m.is_empty()).then(|| m.to_owned())
}

enum LaunchProfile {
    Unset,
    Named(String),
    Ambiguous,
}

/// 기동 인자(금지 인자를 거른 뒤)가 고르는 프로필. 뒤에 온 것이 이긴다.
fn launch_profile(args: &[String]) -> LaunchProfile {
    let mut out = LaunchProfile::Unset;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let value = |i: &mut usize| {
            *i += 1;
            args.get(*i).cloned()
        };
        if a == "--profile" || a == "-p" {
            out = value(&mut i).map_or(LaunchProfile::Ambiguous, LaunchProfile::Named);
        } else if let Some(v) = a.strip_prefix("--profile=") {
            out = LaunchProfile::Named(v.to_owned());
        } else if a == "-c" || a == "--config" {
            // 설정 덮어쓰기로 프로필을 바꾸면 값 모양이 다양해 읽지 않고 모른다로 둔다.
            let v = value(&mut i).unwrap_or_default();
            if config_key(&v) == "profile" {
                out = LaunchProfile::Ambiguous;
            }
        } else if let Some(v) = a.strip_prefix("--config=") {
            if config_key(v) == "profile" {
                out = LaunchProfile::Ambiguous;
            }
        } else if let Some(v) = a.strip_prefix("-c").filter(|v| !v.is_empty()) {
            if config_key(v) == "profile" {
                out = LaunchProfile::Ambiguous;
            }
        } else if let Some(v) = a.strip_prefix("-p").filter(|v| !v.is_empty()) {
            out = LaunchProfile::Named(v.to_owned());
        }
        i += 1;
    }
    out
}

fn config_key(raw: &str) -> &str {
    raw.split('=').next().unwrap_or("").trim()
}

// ─── 읽기 ───

struct Cursor<'a> {
    s: &'a [u8],
    i: usize,
}

type Parsed<T> = Option<T>;

fn parse(text: &str) -> Parsed<Config> {
    let mut c = Cursor {
        s: text.as_bytes(),
        i: 0,
    };
    let mut cfg = Config::default();
    // 지금 들어 있는 표. 맨 위는 빈 경로이고, 배열 표(`[[…]]`)는 안을 읽지 않는다.
    let mut table: Vec<String> = vec![];
    let mut skip_table = false;
    loop {
        c.skip_blank();
        let Some(b) = c.peek() else {
            return Some(cfg);
        };
        if b == b'[' {
            c.i += 1;
            skip_table = c.peek() == Some(b'[');
            if skip_table {
                c.i += 1;
            }
            table = c.key_path()?;
            c.expect(b']')?;
            if skip_table {
                c.expect(b']')?;
            }
            if !skip_table && table.first().map(String::as_str) == Some("profiles") {
                // `[profiles]` 자체의 `x = { … }`는 아래 키 분기가 맡는다.
                if let Some(name) = table.get(1) {
                    cfg.profiles.entry(name.clone()).or_default();
                }
            }
            c.end_of_line()?;
            continue;
        }
        let key = c.key_path()?;
        c.skip_spaces();
        c.expect(b'=')?;
        c.skip_spaces();
        let val = c.value()?;
        c.end_of_line()?;
        if skip_table {
            continue;
        }
        let path: Vec<&str> = table.iter().chain(key.iter()).map(String::as_str).collect();
        match path.as_slice() {
            ["model"] => cfg.model = Some(val),
            ["profile"] => cfg.profile = Some(val),
            ["profiles", name, "model"] => {
                cfg.profiles.insert((*name).to_owned(), Some(val));
            }
            // `profiles.x = { … }`: 프로필 안을 표 머리 밖에 인라인 표로 적어 읽지 않았다.
            ["profiles", name] => {
                cfg.profiles.entry((*name).to_owned()).or_default();
                cfg.profiles_opaque = true;
            }
            ["profiles", name, ..] => {
                cfg.profiles.entry((*name).to_owned()).or_default();
            }
            ["profiles"] => cfg.profiles_opaque = true,
            _ => {}
        }
    }
}

impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn starts(&self, p: &str) -> bool {
        self.s[self.i..].starts_with(p.as_bytes())
    }

    fn expect(&mut self, b: u8) -> Parsed<()> {
        self.skip_spaces();
        (self.peek() == Some(b)).then(|| self.i += 1)
    }

    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.i += 1;
        }
    }

    fn skip_comment(&mut self) {
        if self.peek() == Some(b'#') {
            while !matches!(self.peek(), None | Some(b'\n')) {
                self.i += 1;
            }
        }
    }

    /// 공백·빈 줄·주석.
    fn skip_blank(&mut self) {
        loop {
            self.skip_spaces();
            self.skip_comment();
            if matches!(self.peek(), Some(b'\n' | b'\r')) {
                self.i += 1;
            } else {
                return;
            }
        }
    }

    /// 값이나 표 머리 뒤: 주석 뒤 줄 끝(또는 파일 끝)이어야 한다.
    fn end_of_line(&mut self) -> Parsed<()> {
        self.skip_spaces();
        self.skip_comment();
        match self.peek() {
            None => Some(()),
            Some(b'\n') => {
                self.i += 1;
                Some(())
            }
            Some(b'\r') if self.s.get(self.i + 1) == Some(&b'\n') => {
                self.i += 2;
                Some(())
            }
            _ => None,
        }
    }

    /// 점으로 이은 키(`a."b c".d`). 마디마다 맨 글자 키이거나 따옴표 키다.
    fn key_path(&mut self) -> Parsed<Vec<String>> {
        let mut out = vec![];
        loop {
            self.skip_spaces();
            let seg = match self.peek()? {
                b'"' => self.basic_string()?,
                b'\'' => self.literal_string()?,
                b if is_bare(b) => {
                    let start = self.i;
                    while self.peek().is_some_and(is_bare) {
                        self.i += 1;
                    }
                    String::from_utf8_lossy(&self.s[start..self.i]).into_owned()
                }
                _ => return None,
            };
            out.push(seg);
            self.skip_spaces();
            if self.peek() == Some(b'.') {
                self.i += 1;
            } else {
                return Some(out);
            }
        }
    }

    fn value(&mut self) -> Parsed<Val> {
        match self.peek()? {
            b'"' if self.starts("\"\"\"") => {
                self.multiline(b'"')?;
                Some(Val::Other)
            }
            b'\'' if self.starts("'''") => {
                self.multiline(b'\'')?;
                Some(Val::Other)
            }
            b'"' => self.basic_string().map(Val::Str),
            b'\'' => self.literal_string().map(Val::Str),
            b'[' | b'{' => {
                self.balanced()?;
                Some(Val::Other)
            }
            _ => {
                // 숫자·불리언·날짜: 줄 끝이나 주석까지.
                while !matches!(self.peek(), None | Some(b'\n' | b'#')) {
                    self.i += 1;
                }
                Some(Val::Other)
            }
        }
    }

    fn basic_string(&mut self) -> Parsed<String> {
        self.i += 1;
        let mut out = vec![];
        loop {
            match self.peek()? {
                b'"' => {
                    self.i += 1;
                    return String::from_utf8(out).ok();
                }
                b'\n' => return None,
                b'\\' => {
                    self.i += 1;
                    out.push(match self.peek()? {
                        b'"' => b'"',
                        b'\\' => b'\\',
                        b'n' => b'\n',
                        b't' => b'\t',
                        // 그 밖의 이스케이프(`\uXXXX` 등)는 모델·프로필 이름에 쓰이지 않는다. 모양을 알 수 없다.
                        _ => return None,
                    });
                    self.i += 1;
                }
                b => {
                    out.push(b);
                    self.i += 1;
                }
            }
        }
    }

    fn literal_string(&mut self) -> Parsed<String> {
        self.i += 1;
        let start = self.i;
        while self.peek()? != b'\'' {
            if self.peek()? == b'\n' {
                return None;
            }
            self.i += 1;
        }
        let s = String::from_utf8_lossy(&self.s[start..self.i]).into_owned();
        self.i += 1;
        Some(s)
    }

    /// `"""…"""`·`'''…'''`를 건너뛴다(닫는 따옴표 앞에 따옴표가 두 개까지 더 붙을 수 있다). 기본 문자열은 `\`가 다음 글자를
    /// 이스케이프한다.
    fn multiline(&mut self, q: u8) -> Parsed<()> {
        self.i += 3;
        loop {
            match self.peek()? {
                b'\\' if q == b'"' => self.i += 2,
                b if b == q && self.s[self.i..].starts_with(&[q, q, q]) => {
                    self.i += 3;
                    for _ in 0..2 {
                        if self.peek() == Some(q) {
                            self.i += 1;
                        }
                    }
                    return Some(());
                }
                _ => self.i += 1,
            }
        }
    }

    /// 배열·인라인 표 하나를 짝이 맞을 때까지 건너뛴다. 안의 문자열·주석은 괄호로 세지 않는다.
    fn balanced(&mut self) -> Parsed<()> {
        let mut depth = 0usize;
        loop {
            match self.peek()? {
                b'[' | b'{' => {
                    depth += 1;
                    self.i += 1;
                }
                b']' | b'}' => {
                    depth -= 1;
                    self.i += 1;
                    if depth == 0 {
                        return Some(());
                    }
                }
                b'#' => self.skip_comment(),
                b'"' if self.starts("\"\"\"") => self.multiline(b'"')?,
                b'\'' if self.starts("'''") => self.multiline(b'\'')?,
                b'"' => {
                    self.basic_string()?;
                }
                b'\'' => {
                    self.literal_string()?;
                }
                _ => self.i += 1,
            }
        }
    }
}

fn is_bare(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(toml: &str, args: &[&str]) -> Option<String> {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        default_model(toml, &args)
    }

    // 잡는 결함: 줄 단위 정규식이 인용 키(`"model" = …`)와 점 찍은 키를 놓치거나, 여러 줄 문자열·배열 안의 `model = …`·`[…]`
    // 줄을 설정으로 집어 엉뚱한 모델·'맨 위 끝'으로 읽는다.
    // 기대값 출처: TOML 1.0 문법(키·여러 줄 문자열), F1-3 재검토 지적 G2-1.
    #[test]
    fn reads_only_real_top_level_model() {
        assert_eq!(
            model("\"model\" = \"gpt-6-luna\"\n", &[]).as_deref(),
            Some("gpt-6-luna")
        );
        assert_eq!(
            model("model = 'gpt-6-luna' # 주석\n", &[]).as_deref(),
            Some("gpt-6-luna")
        );
        // 여러 줄 문자열 안의 가짜 model·표 머리는 건너뛴다.
        let fake = "instructions = \"\"\"\nmodel = \"fake\"\n[profiles.x]\n\"\"\"\ndev = '''\n[a]\nmodel = 'fake2'\n'''\nmodel = \"real\"\n";
        assert_eq!(model(fake, &[]).as_deref(), Some("real"));
        // 진짜 model이 없고 문자열 안에만 있으면 모른다.
        assert_eq!(
            model("instructions = \"\"\"\nmodel = \"fake\"\n\"\"\"\n", &[]),
            None
        );
        // 여러 줄 배열 안의 `[` 줄을 표 머리로 읽지 않는다.
        assert_eq!(
            model(
                "notify = [\n  [\"a\", \"b\"], # [x]\n  \"c\",\n]\nmodel = \"gpt-6-luna\"\n",
                &[]
            )
            .as_deref(),
            Some("gpt-6-luna")
        );
        // 첫 표 머리 뒤의 model은 맨 위 설정이 아니다.
        assert_eq!(model("[tui]\nmodel = \"x\"\n", &[]), None);
        // 값이 문자열이 아니거나 비었으면 모른다.
        assert_eq!(model("model = 5\n", &[]), None);
        assert_eq!(model("model = \"\"\n", &[]), None);
        // 모양을 읽지 못하면 모른다.
        assert_eq!(model("model = \"a\nmodel = \"b\"\n", &[]), None);
    }

    // 잡는 결함: `profile = "fast"`면 프로필에 모델이 있어도 무조건 모른다고 하거나, 기동 인자의 `--profile`/`-p`를 안 본다.
    // 기대값 출처: codex 설정에서 프로필 값이 맨 위 값을 덮는다는 동작(research/03 3절), G2-1 지시.
    #[test]
    fn applies_profile_from_config_or_launch_args() {
        let toml = "model = \"top\"\nprofile = \"fast\"\n[profiles.fast]\nmodel = \"gpt-6-mini\"\n[profiles.slow]\nmodel = \"gpt-6-pro\"\n[profiles.plain]\napproval_policy = \"never\"\n";
        assert_eq!(model(toml, &[]).as_deref(), Some("gpt-6-mini"));
        for args in [
            &["--profile", "slow"][..],
            &["-p", "slow"],
            &["--profile=slow"],
            &["-pslow"],
            &["--profile", "fast", "-p", "slow"],
        ] {
            assert_eq!(model(toml, args).as_deref(), Some("gpt-6-pro"), "{args:?}");
        }
        // 프로필에 model이 없으면 맨 위 model.
        assert_eq!(model(toml, &["-p", "plain"]).as_deref(), Some("top"));
        // 점 찍은 키·인용 표 머리로 적은 프로필.
        let dotted = "profile = \"fast\"\nprofiles.fast.model = \"gpt-6-mini\"\n";
        assert_eq!(model(dotted, &[]).as_deref(), Some("gpt-6-mini"));
        let quoted = "profile = \"fast\"\n[profiles.\"fast\"]\n\"model\" = \"gpt-6-mini\"\n";
        assert_eq!(model(quoted, &[]).as_deref(), Some("gpt-6-mini"));
    }

    // 잡는 결함: 파일형 프로필 파일의 `model`을 문자열이 아니거나 비었는데도 모델로 읽거나, 없는 것과 모르는 것을 섞는다.
    // 기대값 출처: TOML 값 모양(문자열만 모델 이름이 된다). 경우: 문자열, 없음, 숫자, 빈 문자열, 깨진 모양.
    #[test]
    fn file_profile_model_distinguishes_unset_from_unknown() {
        let read = |t: &str| match file_profile_model(t) {
            FileProfileModel::Set(m) => Some(Some(m)),
            FileProfileModel::Unset => Some(None),
            FileProfileModel::Unknown => None,
        };
        assert_eq!(
            read("model = \"gpt-6-mini\"\n"),
            Some(Some("gpt-6-mini".into()))
        );
        assert_eq!(read("approval_policy = \"never\"\n"), Some(None));
        assert_eq!(read("model = 5\n"), None);
        assert_eq!(read("model = \"\"\n"), None);
        assert_eq!(read("model = \"a\nmodel = \"b\"\n"), None);
    }

    // 잡는 결함: 가릴 수 없는 프로필(없는 프로필, 설정 덮어쓰기로 바뀐 프로필, 표 밖에 적은 프로필)을 맨 위 model로 대신해
    // 틀린 기본 모델로 effort를 정한다.
    // 기대값 출처: G2-1 지시 '해석이 애매하면 모름'.
    #[test]
    fn unresolvable_profile_is_unknown() {
        let toml = "model = \"top\"\n[profiles.fast]\nmodel = \"gpt-6-mini\"\n";
        assert_eq!(model(toml, &["-p", "nope"]), None);
        assert_eq!(model("model = \"top\"\nprofile = \"nope\"\n", &[]), None);
        for args in [
            &["-c", "profile=\"fast\""][..],
            &["--config", "profile=fast"],
            &["--config=profile=fast"],
            &["-cprofile=fast"],
        ] {
            assert_eq!(model(toml, args), None, "{args:?}");
        }
        // 프로필과 무관한 -c는 영향이 없다.
        assert_eq!(
            model(toml, &["-c", "approval_policy=never"]).as_deref(),
            Some("top")
        );
        assert_eq!(
            model(
                "model = \"top\"\nprofile = \"fast\"\nprofiles = { fast = { model = \"x\" } }\n",
                &[]
            ),
            None
        );
        assert_eq!(model("model = \"top\"\nprofile = 3\n", &[]), None);
    }
}
