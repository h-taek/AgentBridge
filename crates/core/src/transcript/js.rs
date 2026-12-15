//! 옮겨 온 TS 리더의 문자열 규칙. 길이·자르기는 UTF-16 단위(JS `length`·`slice`), 공백은 JS `trim`,
//! 값의 글자화는 JS `String(x)`·`JSON.stringify(x)`와 같게 한다(turns.jsonl 바이트가 지금과 같게).
//!
//! UTF-16 자르기가 써로게이트 쌍 가운데에 걸리면 JS는 외짝 써로게이트를 남기지만 Rust 문자열은 그것을 담지 못해
//! U+FFFD로 바꾼다.

use serde_json::Value;

/// JS `String.prototype.trim`이 지우는 글자(WhiteSpace + LineTerminator).
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'
            | '\u{000A}'
            | '\u{000B}'
            | '\u{000C}'
            | '\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

pub fn trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

pub fn trim_start(s: &str) -> &str {
    s.trim_start_matches(is_js_space)
}

/// JS `s.length`.
pub fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// JS `s.slice(start, end)`(UTF-16 단위, 범위는 이미 0..=len 안).
pub fn slice16(units: &[u16], start: usize, end: usize) -> String {
    String::from_utf16_lossy(&units[start.min(end)..end])
}

/// JS `s.slice(0, n)`.
pub fn head16(s: &str, n: usize) -> String {
    let u: Vec<u16> = s.encode_utf16().collect();
    let end = n.min(u.len());
    slice16(&u, 0, end)
}

/// TS `utf8ByteLength`: 높은 써로게이트를 만나면 4바이트로 세고 다음 단위를 건너뛴다.
pub fn utf8_len16(units: &[u16]) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < units.len() {
        let c = units[i];
        if c < 0x80 {
            n += 1;
        } else if c < 0x800 {
            n += 2;
        } else if (0xd800..=0xdbff).contains(&c) {
            n += 4;
            i += 1;
        } else {
            n += 3;
        }
        i += 1;
    }
    n
}

/// JS의 참 값인가(`if (x)`).
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `x ?? fallback`의 값이 있는 쪽(undefined·null이면 없다).
pub fn present(v: Option<&Value>) -> Option<&Value> {
    match v {
        None | Some(Value::Null) => None,
        Some(v) => Some(v),
    }
}

/// 객체의 칸. 객체가 아니면 없다(JS에서 원시값의 칸은 undefined).
pub fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_object().and_then(|o| o.get(key))
}

/// 칸이 문자열이면 그 값.
pub fn get_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    get(v, key).and_then(Value::as_str)
}

/// JS `String(x)`.
pub fn string(v: &Value) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => number(n),
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::Null => String::new(),
                x => string(x),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

/// JS `Number.prototype.toString()`. JSON에서 읽은 수는 JS에서 모두 배정밀도라 그 값으로 적는다.
pub fn number(n: &serde_json::Number) -> String {
    let f = match n.as_f64() {
        Some(f) => f,
        None => return n.to_string(),
    };
    if f == 0.0 {
        return "0".to_owned();
    }
    if !f.is_finite() {
        return "null".to_owned();
    }
    let neg = f < 0.0;
    // 가장 짧은 왕복 자릿수와 지수: "d.ddde±x".
    let e = format!("{:e}", f.abs());
    let (mant, exp) = e.split_once('e').expect("{:e} has exponent");
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let exp: i32 = exp.parse().expect("exponent");
    let k = digits.len() as i32;
    let n = exp + 1;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let sign = if n - 1 < 0 { '-' } else { '+' };
        let ex = (n - 1).abs();
        if k == 1 {
            format!("{digits}e{sign}{ex}")
        } else {
            format!("{}.{}e{sign}{ex}", &digits[..1], &digits[1..])
        }
    };
    if neg { format!("-{body}") } else { body }
}

/// JS `JSON.stringify(x)`(들여쓰기 없음). 객체 칸 순서는 JS 규칙: 배열 첨자 꼴 키를 오름차순으로 먼저, 나머지는 넣은 순서.
pub fn stringify(v: &Value) -> String {
    let mut out = String::new();
    write_json(v, &mut out);
    out
}

fn array_index(k: &str) -> Option<u32> {
    let n: u32 = k.parse().ok()?;
    (n != u32::MAX && n.to_string() == k).then_some(n)
}

fn write_json(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&number(n)),
        Value::String(s) => out.push_str(&serde_json::to_string(s).expect("string serializes")),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(x, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            let mut idx: Vec<(u32, &String, &Value)> = vec![];
            let mut rest: Vec<(&String, &Value)> = vec![];
            for (k, x) in o {
                match array_index(k) {
                    Some(n) => idx.push((n, k, x)),
                    None => rest.push((k, x)),
                }
            }
            idx.sort_by_key(|(n, _, _)| *n);
            out.push('{');
            let all = idx.into_iter().map(|(_, k, x)| (k, x)).chain(rest);
            for (i, (k, x)) in all.enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).expect("key serializes"));
                out.push(':');
                write_json(x, out);
            }
            out.push('}');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // 잡는 결함: 도구 인자·결과 요약(turns.jsonl에 실림)의 글자화가 지금 TS와 달라 같은 transcript에서 다른 바이트가
    // 나온다. 정답 파일의 입력에는 수·숫자 키가 없어 이 길을 지나지 않는다. 기대값은 Node의 JSON.stringify·String 결과.
    #[test]
    fn stringify_follows_js() {
        let v: Value = serde_json::from_str(
            r#"{"b":1,"10":2,"2":[1.5,1e21,1e-7,-0.000001,123456789012345678],"a":null}"#,
        )
        .unwrap();
        assert_eq!(
            stringify(&v),
            r#"{"2":[1.5,1e+21,1e-7,-0.000001,123456789012345680],"10":2,"b":1,"a":null}"#
        );
        assert_eq!(string(&json!([1, null, "x", [2, 3]])), "1,,x,2,3");
        assert_eq!(string(&json!({"a": 1})), "[object Object]");
    }

    // 잡는 결함: 공백 판정이 JS와 달라(Rust trim은 U+0085를 지우고 U+FEFF를 남긴다) 빈 턴 판정·사용자 글이 달라진다.
    #[test]
    fn trim_follows_js() {
        assert_eq!(trim("\u{FEFF} a \u{0085}"), "a \u{0085}");
    }
}
