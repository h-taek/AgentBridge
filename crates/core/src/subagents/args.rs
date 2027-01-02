//! `agent …`·`session new` 인자 해석(spec/02 4.1·4.9·4.14절의 거절 문구).

use std::collections::BTreeMap;

use crate::error::CoreError;
use crate::harness::Harness;
use crate::protocol::ModelsSetParams;
use crate::types::ModelTier;

/// `--for` 상한(초 + 10이 시각 계산에서 넘치지 않게, `cli_dispatch::wait_for_secs`와 같다).
const MAX_SECS: u64 = 1_000_000_000;

/// 명령 하나가 받는 인자 모양. 이 밖의 인자는 부작용 전에 거절한다.
pub struct Shape<'a> {
    /// 받는 위치 인자 수(서브 이름 하나 또는 없음).
    pub positional: usize,
    /// 값 없는 옵션.
    pub flags: &'a [&'a str],
    /// 값이 따르는 옵션.
    pub values: &'a [&'a str],
}

/// 모양대로 읽은 인자.
#[derive(Debug, Default)]
pub struct Parsed {
    positional: Vec<String>,
    flags: Vec<String>,
    values: BTreeMap<String, String>,
}

/// 인자 전체를 한 번에 읽는다. 모르는 옵션(`알 수 없는 옵션: …`), 남는 위치 인자(`알 수 없는 인자: …`), 같은 옵션 두 번
/// (`<옵션>은 두 번 적지 않는다`), 값이 없거나 다음이 `--`로 시작하는 값 옵션(`<옵션>에 값이 없다`)을 거절한다.
/// `--args`의 값은 하니스의 옵션이라 이 명령의 옵션 이름만 아니면 `--`로 시작해도 값이다.
pub fn parse(args: &[String], shape: &Shape) -> Result<Parsed, CoreError> {
    let mut p = Parsed::default();
    let mut i = 0;
    while i < args.len() {
        let tok = args[i].as_str();
        i += 1;
        if !tok.starts_with("--") {
            if p.positional.len() >= shape.positional {
                return Err(CoreError::invalid(format!("알 수 없는 인자: {tok}")));
            }
            p.positional.push(tok.to_owned());
            continue;
        }
        if p.flags.iter().any(|f| f == tok) || p.values.contains_key(tok) {
            return Err(CoreError::invalid(format!("{tok}은 두 번 적지 않는다")));
        }
        if shape.flags.contains(&tok) {
            p.flags.push(tok.to_owned());
        } else if shape.values.contains(&tok) {
            let own = |v: &str| shape.flags.contains(&v) || shape.values.contains(&v);
            match args.get(i) {
                Some(v) if !v.starts_with("--") || (tok == "--args" && !own(v)) => {
                    p.values.insert(tok.to_owned(), crate::cli::args::value(v));
                    i += 1;
                }
                _ => return Err(CoreError::invalid(format!("{tok}에 값이 없다"))),
            }
        } else {
            return Err(CoreError::invalid(format!("알 수 없는 옵션: {tok}")));
        }
    }
    Ok(p)
}

impl Parsed {
    pub fn has(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }

    pub fn opt(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    /// 1 이상의 정수 옵션(`--last`, `--for`).
    pub fn int_opt(&self, name: &str) -> Result<Option<u64>, CoreError> {
        let Some(v) = self.opt(name) else {
            return Ok(None);
        };
        match v.parse::<u64>() {
            Ok(n) if (1..=MAX_SECS).contains(&n) => Ok(Some(n)),
            _ => Err(CoreError::invalid(format!(
                "{name}에는 1 이상의 정수가 온다"
            ))),
        }
    }

    /// 서브 이름(위치 인자). 없으면 `agent <명령>에는 서브 이름이 온다`.
    pub fn name(&self, action: &str) -> Result<&str, CoreError> {
        self.positional
            .first()
            .map(String::as_str)
            .ok_or_else(|| CoreError::invalid(format!("agent {action}에는 서브 이름이 온다")))
    }

    /// 서브 이름이 있으면 그것.
    pub fn name_opt(&self) -> Option<&str> {
        self.positional.first().map(String::as_str)
    }
}

/// 쉼표 하니스 목록. 옵션이 없으면 `default`. 값이 비면 `--harness에 값이 없다`, 모르면 `모르는 하니스다: <이름>`.
/// 같은 하니스를 겹쳐 적으면 그대로 둔다(그만큼 뜬다).
pub fn harnesses(raw: Option<&str>, default: &[Harness]) -> Result<Vec<Harness>, CoreError> {
    let Some(raw) = raw else {
        return Ok(default.to_vec());
    };
    let names: Vec<&str> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if names.is_empty() {
        return Err(CoreError::invalid("--harness에 값이 없다"));
    }
    names
        .into_iter()
        .map(|n| {
            Harness::parse(n).ok_or_else(|| CoreError::invalid(format!("모르는 하니스다: {n}")))
        })
        .collect()
}

/// `--model`·`--effort`를 하니스별 값으로. 하니스가 한 종류면 값만 받고, 여럿이면 `하니스=값,…` 짝만 받는다.
pub fn harness_pairs(
    flag: &str,
    raw: Option<&str>,
    harnesses: &[Harness],
) -> Result<BTreeMap<Harness, String>, CoreError> {
    let mut out = BTreeMap::new();
    let Some(raw) = raw else {
        return Ok(out);
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(CoreError::invalid(format!("{flag}에 값이 없다")));
    }
    if !raw.contains('=') {
        let mut kinds = harnesses.to_vec();
        kinds.sort();
        kinds.dedup();
        if kinds.len() > 1 {
            return Err(CoreError::invalid(
                "하니스가 여럿이면 --model과 --effort는 claude=claude-opus-5-5처럼 하니스별로 쓴다",
            ));
        }
        if let Some(h) = kinds.first() {
            out.insert(*h, raw.to_owned());
        }
        return Ok(out);
    }
    for part in raw.split(',') {
        let entry = part.trim();
        let Some((h, v)) = entry.split_once('=') else {
            return Err(CoreError::invalid(format!(
                "{flag}의 짝 형식이 맞지 않는다: {entry}"
            )));
        };
        let (h, v) = (h.trim(), v.trim());
        if h.is_empty() {
            return Err(CoreError::invalid(format!(
                "{flag}에 하니스가 없다: {entry}"
            )));
        }
        if v.is_empty() {
            return Err(CoreError::invalid(format!("{flag}의 {h} 값이 비어 있다")));
        }
        match Harness::parse(h).filter(|x| harnesses.contains(x)) {
            Some(x) => {
                if out.insert(x, v.to_owned()).is_some() {
                    return Err(CoreError::invalid(format!("{flag}의 {h}가 두 번 있다")));
                }
            }
            None => {
                return Err(CoreError::invalid(format!(
                    "{flag}의 {h}는 --harness에 없다"
                )));
            }
        }
    }
    Ok(out)
}

/// `--effort`는 `--model`과 함께만.
pub fn check_effort_has_model(
    models: &BTreeMap<Harness, String>,
    efforts: &BTreeMap<Harness, String>,
) -> Result<(), CoreError> {
    match efforts.keys().find(|h| !models.contains_key(h)) {
        Some(h) => Err(CoreError::invalid(format!(
            "{h}에 --effort만 있다. --model과 함께 쓴다"
        ))),
        None => Ok(()),
    }
}

fn is_control(c: char) -> bool {
    c.is_control() || c == '\u{2028}' || c == '\u{2029}'
}

fn non_negative(raw: &str, label: &str) -> Result<f64, CoreError> {
    let t = raw.trim();
    if t.is_empty() {
        return Err(CoreError::invalid(format!("{label}에 숫자가 온다")));
    }
    match t.parse::<f64>() {
        Ok(n) if n.is_finite() && n >= 0.0 => Ok(n),
        _ => Err(CoreError::invalid(format!(
            "{label}에는 0 이상의 숫자가 온다: {raw}"
        ))),
    }
}

/// `agent models set <모델 id> [--coding N] [--reasoning N] [--agent N] [--price 입력/출력] [--note "문구"] [--tier 등급 [--harness 하니스]]`.
pub fn model_score(args: &[String]) -> Result<ModelsSetParams, CoreError> {
    let id = match args.first() {
        Some(id) if !id.starts_with("--") => id.clone(),
        _ => return Err(CoreError::invalid("모델 id가 없다")),
    };
    if id.chars().any(is_control) {
        return Err(CoreError::invalid(
            "모델 id에 줄바꿈이나 제어 문자를 넣지 않는다",
        ));
    }
    if id.trim() != id {
        return Err(CoreError::invalid(
            "모델 id는 공백으로 시작하거나 끝나지 않는다",
        ));
    }
    let mut p = ModelsSetParams {
        id,
        coding: None,
        reasoning: None,
        agent: None,
        price_in: None,
        price_out: None,
        note: None,
        tier: None,
        harness: None,
    };
    let mut seen: Vec<&str> = vec![];
    let mut i = 1;
    while i < args.len() {
        let tok = args[i].as_str();
        if !tok.starts_with("--") {
            return Err(CoreError::invalid(format!("알 수 없는 인자: {tok}")));
        }
        if !matches!(
            tok,
            "--coding" | "--reasoning" | "--agent" | "--price" | "--note" | "--tier" | "--harness"
        ) {
            return Err(CoreError::invalid(format!("알 수 없는 옵션: {tok}")));
        }
        if seen.contains(&tok) {
            return Err(CoreError::invalid(format!("{tok}은 두 번 적지 않는다")));
        }
        seen.push(tok);
        let v = match args.get(i + 1) {
            Some(v) if !v.starts_with("--") => v.as_str(),
            _ => return Err(CoreError::invalid(format!("{tok}에 값이 없다"))),
        };
        i += 2;
        match tok {
            "--coding" => p.coding = Some(non_negative(v, tok)?),
            "--reasoning" => p.reasoning = Some(non_negative(v, tok)?),
            "--agent" => p.agent = Some(non_negative(v, tok)?),
            "--price" => {
                let parts: Vec<&str> = v.split('/').collect();
                if parts.len() != 2 || parts.iter().any(|x| x.trim().is_empty()) {
                    return Err(CoreError::invalid(format!(
                        "--price는 입력/출력 형식이다: {v}"
                    )));
                }
                p.price_in = Some(non_negative(parts[0], "--price 입력")?);
                p.price_out = Some(non_negative(parts[1], "--price 출력")?);
            }
            "--note" => {
                if v.chars().any(is_control) {
                    return Err(CoreError::invalid(
                        "--note에 줄바꿈이나 제어 문자를 넣지 않는다",
                    ));
                }
                p.note = Some(v.to_owned());
            }
            "--harness" => {
                p.harness = Some(Harness::parse(v).ok_or_else(|| {
                    CoreError::invalid(format!(
                        "--harness는 claude·codex·agy·opencode·hermes 중 하나다: {v}"
                    ))
                })?);
            }
            _ => {
                p.tier = Some(match v {
                    "frontier" => ModelTier::Frontier,
                    "smart" => ModelTier::Smart,
                    "standard" => ModelTier::Standard,
                    "light" => ModelTier::Light,
                    "off" => ModelTier::Off,
                    _ => {
                        return Err(CoreError::invalid(format!(
                            "--tier는 frontier·smart·standard·light·off 중 하나다: {v}"
                        )));
                    }
                });
            }
        }
    }
    if seen.is_empty() {
        return Err(CoreError::invalid(
            "적을 값이 하나도 없다 (--coding --reasoning --agent --price --note --tier 중 하나 이상)",
        ));
    }
    if p.harness.is_some() && p.tier.is_none() {
        return Err(CoreError::invalid("--harness는 --tier와 함께 쓴다"));
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| (*x).to_owned()).collect()
    }

    fn err<T: std::fmt::Debug>(r: Result<T, CoreError>) -> String {
        r.unwrap_err().message
    }

    // 잡는 결함: 하니스가 여럿인데 값 하나를 모든 하니스에 묶거나, 짝이 `--harness`에 없는 하니스를 받아 엉뚱한 서브에
    // 모델을 넘긴다. 같은 하니스를 겹쳐 띄우면(claude,claude) 값 하나를 받아야 한다.
    // 기대값 출처: spec/02 4.9절 '모델과 effort' 표.
    #[test]
    fn model_pairs_follow_harness_count() {
        use Harness::*;
        let one = harness_pairs("--model", Some("m"), &[Claude, Claude]).unwrap();
        assert_eq!(one, BTreeMap::from([(Claude, "m".to_owned())]));
        assert_eq!(
            err(harness_pairs("--model", Some("m"), &[Claude, Codex])),
            "하니스가 여럿이면 --model과 --effort는 claude=claude-opus-5-5처럼 하니스별로 쓴다"
        );
        let two = harness_pairs("--model", Some("claude=a, codex=b"), &[Claude, Codex]).unwrap();
        assert_eq!(two[&Codex], "b");
        assert_eq!(
            err(harness_pairs("--model", Some("agy=x"), &[Claude])),
            "--model의 agy는 --harness에 없다"
        );
        assert_eq!(
            err(harness_pairs("--effort", Some("claude"), &[Claude, Codex])),
            "하니스가 여럿이면 --model과 --effort는 claude=claude-opus-5-5처럼 하니스별로 쓴다"
        );
        assert_eq!(
            err(harness_pairs(
                "--model",
                Some("claude=a,codex"),
                &[Claude, Codex]
            )),
            "--model의 짝 형식이 맞지 않는다: codex"
        );
        assert_eq!(
            err(harness_pairs("--model", Some("=a"), &[Claude])),
            "--model에 하니스가 없다: =a"
        );
        assert_eq!(
            err(harness_pairs("--model", Some("claude="), &[Claude])),
            "--model의 claude 값이 비어 있다"
        );
        assert_eq!(
            err(harness_pairs(
                "--model",
                Some("claude=a,claude=b"),
                &[Claude]
            )),
            "--model의 claude가 두 번 있다"
        );
        let effort = BTreeMap::from([(Codex, "high".to_owned())]);
        assert_eq!(
            err(check_effort_has_model(&one, &effort)),
            "codex에 --effort만 있다. --model과 함께 쓴다"
        );
    }

    // 잡는 결함: 숫자 옵션에 0·문자를 받아 조용히 기본값으로 돌거나, 값 자리에 다음 옵션을 값으로 먹는다.
    // 기대값 출처: spec/02 4.1절.
    #[test]
    fn numeric_and_value_options_refuse() {
        let shape = Shape {
            positional: 1,
            flags: &["--screen"],
            values: &["--last", "--prompt"],
        };
        let last = |a: &[&str]| parse(&v(a), &shape).and_then(|p| p.int_opt("--last"));
        assert_eq!(
            err(last(&["--last", "0"])),
            "--last에는 1 이상의 정수가 온다"
        );
        assert_eq!(last(&["--last", "1"]).unwrap(), Some(1));
        assert_eq!(
            err(parse(&v(&["--prompt", "--screen"]), &shape)),
            "--prompt에 값이 없다"
        );
        assert_eq!(
            err(parse(&v(&["--prompt"]), &shape)),
            "--prompt에 값이 없다"
        );
        assert_eq!(err(harnesses(Some(" , "), &[])), "--harness에 값이 없다");
        assert_eq!(err(harnesses(Some("claude,x"), &[])), "모르는 하니스다: x");
    }

    // 잡는 결함: 모델표 기록 인자에서 형식이 틀린 값을 받아 파일에 쓰거나, 같은 옵션을 두 번 받아 앞 값을 덮는다.
    // 기대값 출처: spec/02 4.14절 'agent models set'.
    #[test]
    fn model_score_args_refuse() {
        let p = model_score(&v(&[
            "m", "--price", "1/2.5", "--tier", "smart", "--note", "",
        ]))
        .unwrap();
        assert_eq!((p.price_in, p.price_out), (Some(1.0), Some(2.5)));
        assert_eq!(
            (p.tier, p.note.as_deref()),
            (Some(ModelTier::Smart), Some(""))
        );
        assert_eq!(err(model_score(&v(&["--coding", "1"]))), "모델 id가 없다");
        assert_eq!(
            err(model_score(&v(&["m"]))),
            "적을 값이 하나도 없다 (--coding --reasoning --agent --price --note --tier 중 하나 이상)"
        );
        assert_eq!(
            err(model_score(&v(&["m", "--price", "3"]))),
            "--price는 입력/출력 형식이다: 3"
        );
        assert_eq!(
            err(model_score(&v(&["m", "--price", "1/"]))),
            "--price는 입력/출력 형식이다: 1/"
        );
        assert_eq!(
            err(model_score(&v(&["m", "--tier", "top"]))),
            "--tier는 frontier·smart·standard·light·off 중 하나다: top"
        );
        let p = model_score(&v(&["m", "--tier", "off", "--harness", "agy"])).unwrap();
        assert_eq!(
            (p.tier, p.harness),
            (Some(ModelTier::Off), Some(Harness::Agy))
        );
        assert_eq!(
            err(model_score(&v(&[
                "m",
                "--tier",
                "off",
                "--harness",
                "gemini"
            ]))),
            "--harness는 claude·codex·agy·opencode·hermes 중 하나다: gemini"
        );
        assert_eq!(
            err(model_score(&v(&["m", "--coding", "1", "--harness", "agy"]))),
            "--harness는 --tier와 함께 쓴다"
        );
        assert_eq!(
            err(model_score(&v(&["m", "--x", "1"]))),
            "알 수 없는 옵션: --x"
        );
        assert_eq!(
            err(model_score(&v(&["m", "extra"]))),
            "알 수 없는 인자: extra"
        );
        assert_eq!(
            err(model_score(&v(&["m", "--coding", "1", "--coding", "2"]))),
            "--coding은 두 번 적지 않는다"
        );
        assert_eq!(
            err(model_score(&v(&["m", "--coding", "-1"]))),
            "--coding에는 0 이상의 숫자가 온다: -1"
        );
        assert_eq!(
            err(model_score(&v(&["m", "--agent", "inf"]))),
            "--agent에는 0 이상의 숫자가 온다: inf"
        );
        assert_eq!(
            err(model_score(&v(&["m ", "--coding", "1"]))),
            "모델 id는 공백으로 시작하거나 끝나지 않는다"
        );
    }
}
