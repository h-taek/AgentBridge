//! 명령별 기다림 한도(spec/02 4.1절). 한도를 넘기면 CLI는 실패로 끝내지만 core 쪽 작업은 취소하지 않는다.

use std::time::Duration;

use agentbridge_core::cli_dispatch::wait_for_secs;

const DEFAULT: Duration = Duration::from_secs(10);
const LONG: Duration = Duration::from_secs(30);
/// `agent check --wait`에서 `--for`가 없을 때의 상한(spec/02 4.10절).
const CHECK_DEFAULT_FOR: u64 = 60;

/// 명령의 기다림 한도. `--for` 값이 틀렸으면 인자 오류 문구(`wait_for_secs`와 같은 파서).
pub fn limit_for(argv: &[String]) -> Result<Duration, String> {
    let word = |i: usize| argv.get(i).map(String::as_str);
    Ok(match (word(0), word(1)) {
        (Some("agent"), Some("start" | "close" | "merge" | "models"))
        | (Some("session"), Some("new")) => LONG,
        (Some("agent"), Some("check")) if argv.iter().any(|a| a == "--wait") => {
            let secs = wait_for_secs(argv)?.unwrap_or(CHECK_DEFAULT_FOR);
            Duration::from_secs(secs + 10)
        }
        (Some("browser"), _) => agentbridge_core::browser::limit(&argv[1..]),
        _ => DEFAULT,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_owned).collect()
    }

    // 잡는 결함: 오래 걸리는 명령이 기본 10초에 끊겨, core는 서브를 띄웠는데 CLI는 실패를 낸다.
    // 기대값 출처: spec/02 4.1절 표와 4.10절 `--for` 기본 60초.
    #[test]
    fn limits_follow_spec_table() {
        let l = |s: &str| limit_for(&v(s)).unwrap();
        assert_eq!(l("agent start --title t"), Duration::from_secs(30));
        assert_eq!(l("session new"), Duration::from_secs(30));
        assert_eq!(l("agent check --wait --for 5"), Duration::from_secs(15));
        assert_eq!(l("agent check --wait"), Duration::from_secs(70));
        assert_eq!(l("agent check"), Duration::from_secs(10));
        assert_eq!(l("context"), Duration::from_secs(10));
        assert!(limit_for(&v("agent check --wait --for 0")).is_err());
        assert!(limit_for(&v("agent check --wait --for x")).is_err());
    }
}
