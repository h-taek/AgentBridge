//! 명령 인자 읽기와 거절 결과. 문구는 spec/02 4.1절이다.

use crate::error::CoreError;
use crate::protocol::CliRunResult;

/// 인자가 틀린 거절: `ergane: <문구>`를 표준 오류에 내고 종료 코드 2.
pub fn reject(msg: impl AsRef<str>) -> CliRunResult {
    CliRunResult::err(format!("ergane: {}\n", msg.as_ref()), 2)
}

/// core 쪽 실패: 종류와 상관없이 종료 코드 2(4-1·TS와 같다). 1은 core에 붙지 못한 실행 파일의 몫이다(spec/02 4.1절).
pub fn fail(e: &CoreError) -> CliRunResult {
    CliRunResult::err(format!("ergane: {}\n", e.message), 2)
}

/// `--last 5` 꼴만 받는다. 없으면 `None`, 값이 없거나 다음이 `--`로 시작하면 `<옵션>에 값이 없다`, 값이 1 이상의
/// 정수가 아니면 `<옵션>에는 1 이상의 정수가 온다`.
pub fn int_option(args: &[String], name: &str) -> Result<Option<u64>, String> {
    let Some(v) = str_option(args, name)? else {
        return Ok(None);
    };
    v.parse::<u64>()
        .ok()
        .filter(|n| *n >= 1)
        .map(Some)
        .ok_or_else(|| format!("{name}에는 1 이상의 정수가 온다"))
}

/// CLI가 파일에서 읽은 글(`--*-file`) 앞에 붙여 보내는 표지(BOM). 글이 `--`로 시작하거나 옵션 이름과 같아도 옵션으로 읽히지 않는다.
pub const FILE_TEXT: char = '\u{FEFF}';

/// 옵션의 값. 파일의 글이면 표지를 뗀다.
pub fn value(raw: &str) -> String {
    raw.strip_prefix(FILE_TEXT).unwrap_or(raw).to_owned()
}

/// `--name 값` 꼴. 없으면 `None`, 값이 없거나 다음이 `--`로 시작하면 거절 문구.
pub fn str_option(args: &[String], name: &str) -> Result<Option<String>, String> {
    let Some(i) = args.iter().position(|a| a == name) else {
        return Ok(None);
    };
    match args.get(i + 1) {
        Some(v) if !v.starts_with("--") => Ok(Some(value(v))),
        _ => Err(format!("{name}에 값이 없다")),
    }
}

/// 명령의 전체 인자를 먼저 확인한다: 앞에서 `positionals`개의 위치 인자를 받고, 나머지는 `allowed` 옵션(값 하나씩)만 받는다.
/// 모르는 옵션·남는 인자·값 없는 옵션·겹친 옵션은 거절 문구를 돌려준다. 쓰기 명령이 해석하지 못한 인자를 버린 채
/// 실행하지 않게 하려고 부작용 앞에서 부른다.
pub fn check_args(args: &[String], positionals: usize, allowed: &[&str]) -> Result<(), String> {
    let mut seen: Vec<&str> = vec![];
    let mut taken = 0;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a.starts_with("--") {
            if !allowed.contains(&a) {
                return Err(format!("알 수 없는 옵션이다: {a}"));
            }
            match args.get(i + 1) {
                Some(v) if !v.starts_with("--") => {}
                _ => return Err(format!("{a}에 값이 없다")),
            }
            if seen.contains(&a) {
                return Err(format!("{a}이 두 번 왔다"));
            }
            seen.push(a);
            i += 2;
        } else if taken < positionals {
            taken += 1;
            i += 1;
        } else {
            return Err(format!("알 수 없는 인자다: {a}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| (*x).to_owned()).collect()
    }

    // 잡는 결함: 숫자 옵션이 0·음수·소수·글자·값 없음을 조용히 기본값으로 받아, 모델이 시킨 만큼 받았다고 믿는다.
    #[test]
    fn int_option_accepts_only_positive_integers() {
        assert_eq!(int_option(&v(&["--last", "5"]), "--last"), Ok(Some(5)));
        assert_eq!(int_option(&v(&["--full"]), "--last"), Ok(None));
        let bad = "--last에는 1 이상의 정수가 온다".to_owned();
        for case in [
            v(&["--last", "0"]),
            v(&["--last", "-1"]),
            v(&["--last", "2.5"]),
            v(&["--last", "abc"]),
        ] {
            assert_eq!(int_option(&case, "--last"), Err(bad.clone()), "{case:?}");
        }
        // 값이 없거나 다음이 옵션이면 정수 검사가 아니라 '값이 없다'(spec/02 4.1절).
        let missing = "--last에 값이 없다".to_owned();
        for case in [v(&["--last"]), v(&["--last", "--full"])] {
            assert_eq!(
                int_option(&case, "--last"),
                Err(missing.clone()),
                "{case:?}"
            );
        }
    }

    // 잡는 결함: 값이 필요한 옵션 뒤에 다음 옵션이 와도 그것을 값으로 먹는다.
    #[test]
    fn str_option_rejects_missing_or_flag_value() {
        assert_eq!(
            str_option(&v(&["--name", "x"]), "--name"),
            Ok(Some("x".into()))
        );
        assert_eq!(str_option(&v(&[]), "--name"), Ok(None));
        let bad = "--name에 값이 없다".to_owned();
        assert_eq!(str_option(&v(&["--name"]), "--name"), Err(bad.clone()));
        assert_eq!(
            str_option(&v(&["--name", "--body", "b"]), "--name"),
            Err(bad)
        );
    }

    #[test]
    fn fail_exits_2_for_every_error_kind() {
        // 4-1·TS와 같다: 오류는 모두 2다. 1은 core에 붙지 못한 실행 파일의 몫(spec/02 4.1절).
        for e in [
            CoreError::not_allowed("x"),
            CoreError::invalid("x"),
            CoreError::not_found("x"),
            CoreError::failed("x"),
            CoreError::busy("x"),
        ] {
            assert_eq!(fail(&e).exit_code, 2, "{:?}", e.kind);
        }
    }

    // 잡는 결함: 모르는 옵션·남는 인자·겹친 옵션을 버리고 명령이 실행된다.
    #[test]
    fn check_args_rejects_unknown_extra_and_duplicate() {
        let ok = |a: &[&str], pos, allowed: &[&str]| check_args(&v(a), pos, allowed);
        assert_eq!(ok(&["x", "--name", "n"], 1, &["--name"]), Ok(()));
        assert_eq!(ok(&[], 0, &["--name"]), Ok(()));
        assert_eq!(
            ok(&["x", "--bogus"], 1, &["--name"]),
            Err("알 수 없는 옵션이다: --bogus".into())
        );
        assert_eq!(
            ok(&["x", "y"], 1, &["--name"]),
            Err("알 수 없는 인자다: y".into())
        );
        assert_eq!(
            ok(&["--name"], 0, &["--name"]),
            Err("--name에 값이 없다".into())
        );
        assert_eq!(
            ok(&["--name", "--body"], 0, &["--name", "--body"]),
            Err("--name에 값이 없다".into())
        );
        assert_eq!(
            ok(&["--name", "a", "--name", "b"], 0, &["--name"]),
            Err("--name이 두 번 왔다".into())
        );
    }
}
