//! 명령 인자 읽기와 거절 결과. 문구는 spec/02 4.1절이다.

use crate::error::{CoreError, ErrorKind};
use crate::protocol::CliRunResult;

/// 인자가 틀린 거절: `agentbridge: <문구>`를 표준 오류에 내고 종료 코드 2.
pub fn reject(msg: impl AsRef<str>) -> CliRunResult {
    CliRunResult::err(format!("agentbridge: {}\n", msg.as_ref()), 2)
}

/// core 쪽 실패. 인자 문제(`invalid`)·거절(`not-allowed`)·없는 이름(`not-found`)은 모델이 고쳐 다시 부를 수 있는 입력
/// 거절이라 종료 코드 2, 나머지(`failed`·`busy` 등)는 1이다.
pub fn fail(e: &CoreError) -> CliRunResult {
    let code = match e.kind {
        ErrorKind::Invalid | ErrorKind::NotAllowed | ErrorKind::NotFound => 2,
        _ => 1,
    };
    CliRunResult::err(format!("agentbridge: {}\n", e.message), code)
}

/// `--last 5` 꼴만 받는다. 없으면 `None`, 1 이상의 정수가 아니면 거절 문구.
pub fn int_option(args: &[String], name: &str) -> Result<Option<u64>, String> {
    let Some(i) = args.iter().position(|a| a == name) else {
        return Ok(None);
    };
    args.get(i + 1)
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|n| *n >= 1)
        .map(Some)
        .ok_or_else(|| format!("{name}에는 1 이상의 정수가 온다"))
}

/// `--name 값` 꼴. 없으면 `None`, 값이 없거나 다음이 `--`로 시작하면 거절 문구.
pub fn str_option(args: &[String], name: &str) -> Result<Option<String>, String> {
    let Some(i) = args.iter().position(|a| a == name) else {
        return Ok(None);
    };
    match args.get(i + 1) {
        Some(v) if !v.starts_with("--") => Ok(Some(v.clone())),
        _ => Err(format!("{name}에 값이 없다")),
    }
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
            v(&["--last"]),
        ] {
            assert_eq!(int_option(&case, "--last"), Err(bad.clone()), "{case:?}");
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
    fn fail_exit_codes_split_input_errors_from_breakage() {
        assert_eq!(fail(&CoreError::not_allowed("x")).exit_code, 2);
        assert_eq!(fail(&CoreError::invalid("x")).exit_code, 2);
        assert_eq!(fail(&CoreError::failed("x")).exit_code, 1);
    }
}
