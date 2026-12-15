//! 줄 도장(spec/02 5.2절·spec/03 3.10절): 여는 태그마다 원본 줄 번호 `data-ab-line`을 박는다.
//! TS `viewerStamp.stampLines`와 같은 규칙. 주석·닫는 태그·선언은 건드리지 않고, `script`·`style`·`textarea`·`title`
//! 안쪽은 태그로 읽지 않는다. 출력 줄 수는 입력과 같다. 이미 박힌 속성은 다시 박지 않는다.

use regex::Regex;
use std::sync::OnceLock;

const STAMP_ATTR: &str = "data-ab-line";
const RAW_TEXT: [&str; 4] = ["script", "style", "textarea", "title"];

fn stamped_attr_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // `\b`는 ASCII 경계로 맞춘다(JS 정규식과 같다).
    RE.get_or_init(|| Regex::new(r"(?-u:\b)data-ab-line\s*=").expect("regex"))
}

fn is_name_start(b: u8) -> bool {
    b.is_ascii_alphabetic()
}

fn is_name_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'.' | b'-')
}

/// `<` 바로 다음이 태그 이름이면 그 이름(바이트 범위), 아니면 빈 범위.
fn tag_name_at(html: &[u8], i: usize) -> (usize, usize) {
    if i >= html.len() || !is_name_start(html[i]) {
        return (i, i);
    }
    let mut j = i + 1;
    while j < html.len() && is_name_char(html[j]) {
        j += 1;
    }
    (i, j)
}

/// 여는 태그의 `>`를 찾는다. 따옴표 안의 `>`는 끝이 아니다. 없으면 `None`.
fn find_tag_end(html: &[u8], from: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (k, &c) in html.iter().enumerate().skip(from) {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        if c == b'"' || c == b'\'' {
            quote = Some(c);
            continue;
        }
        if c == b'>' {
            return Some(k);
        }
    }
    None
}

/// 원시 텍스트 요소의 닫는 태그 `</name` 위치(대소문자 무시). 없으면 `None`.
fn find_close_tag(html: &[u8], from: usize, name: &str) -> Option<usize> {
    let want = format!("</{}", name.to_ascii_lowercase());
    let want = want.as_bytes();
    if want.len() > html.len() {
        return None;
    }
    (from..=html.len() - want.len()).find(|&k| html[k..k + want.len()].eq_ignore_ascii_case(want))
}

fn count_newlines(s: &[u8]) -> usize {
    s.iter().filter(|&&c| c == b'\n').count()
}

pub fn stamp_lines(html: &str) -> String {
    let src = html.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(src.len() + 32);
    let mut i = 0usize;
    let mut line = 1usize;

    // src[i..stop]를 그대로 옮기고 줄 수를 센다.
    let take = |out: &mut Vec<u8>, i: &mut usize, line: &mut usize, stop: usize| {
        let chunk = &src[*i..stop];
        out.extend_from_slice(chunk);
        *line += count_newlines(chunk);
        *i = stop;
    };

    while i < src.len() {
        let c = src[i];
        if c != b'<' {
            if c == b'\n' {
                line += 1;
            }
            out.push(c);
            i += 1;
            continue;
        }

        // 주석: 안쪽은 태그가 아니다.
        if src[i..].starts_with(b"<!--") {
            let end = find_sub(src, i + 4, b"-->");
            take(
                &mut out,
                &mut i,
                &mut line,
                end.map_or(src.len(), |e| e + 3),
            );
            continue;
        }

        // 닫는 태그·선언·처리 지시: 도장 대상이 아니다.
        if src[i..].starts_with(b"</") || src[i..].starts_with(b"<!") || src[i..].starts_with(b"<?")
        {
            let end = src[i..].iter().position(|&b| b == b'>').map(|p| p + i);
            take(
                &mut out,
                &mut i,
                &mut line,
                end.map_or(src.len(), |e| e + 1),
            );
            continue;
        }

        let (ns, ne) = tag_name_at(src, i + 1);
        if ns == ne {
            // 글자로 쓰인 `<`.
            out.push(c);
            i += 1;
            continue;
        }
        let name = std::str::from_utf8(&src[ns..ne]).unwrap_or("");

        let Some(end) = find_tag_end(src, ne) else {
            // 닫히지 않은 태그: 남은 것을 그대로 옮기고 끝낸다.
            take(&mut out, &mut i, &mut line, src.len());
            continue;
        };

        let open_tag = &src[i..=end];
        let attrs = std::str::from_utf8(&src[ne..end]).unwrap_or("");
        if stamped_attr_re().is_match(attrs) {
            out.extend_from_slice(open_tag);
        } else {
            out.extend_from_slice(format!("<{name} {STAMP_ATTR}=\"{line}\"").as_bytes());
            out.extend_from_slice(attrs.as_bytes());
            out.push(b'>');
        }
        line += count_newlines(open_tag);
        i = end + 1;

        // 원시 텍스트 요소는 닫는 태그 앞까지 통째로 건너뛴다.
        let lower = name.to_ascii_lowercase();
        if RAW_TEXT.contains(&lower.as_str()) && !open_tag.ends_with(b"/>") {
            let close = find_close_tag(src, i, name);
            take(&mut out, &mut i, &mut line, close.unwrap_or(src.len()));
        }
    }

    // 입력은 UTF-8이고, 우리가 넣은 것은 ASCII 조각뿐이라 결과도 UTF-8이다.
    String::from_utf8(out).expect("stamp keeps utf-8")
}

fn find_sub(hay: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if from > hay.len() || needle.len() > hay.len() - from {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&k| &hay[k..k + needle.len()] == needle)
}
