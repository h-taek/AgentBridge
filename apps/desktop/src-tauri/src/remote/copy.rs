//! 이 기기의 파일을 원격 기기로 올려 복사하기(spec/02 6.12절). 거절의 모양은 이 기기 안의 복사(`fs_copy`)와 같다.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::wire::{self, Caller, Door, Hello};
use crate::error::{AppError, AppResult};
use crate::platform::fs::join;

pub struct Dest<'a, D> {
    pub caller: &'a Caller,
    pub door: &'a D,
    pub me: &'a Hello,
}

/// 올릴 것 하나: 이 기기의 경로와 원격에 놓을 자리.
struct Item {
    from: PathBuf,
    to: PathBuf,
    is_dir: bool,
}

/// 폴더는 안까지 펼친다. 링크는 따라간 내용을 올린다. 자기 위 폴더를 가리키는 링크는 끝이 없어 거절한다.
fn walk(
    from: PathBuf,
    to: PathBuf,
    above: &mut Vec<PathBuf>,
    out: &mut Vec<Item>,
) -> AppResult<()> {
    let is_dir = std::fs::metadata(&from)?.is_dir();
    out.push(Item {
        from: from.clone(),
        to: to.clone(),
        is_dir,
    });
    if !is_dir {
        return Ok(());
    }
    let real = std::fs::canonicalize(&from)?;
    if above.contains(&real) {
        return Err(AppError::invalid(format!(
            "자기 위 폴더를 가리키는 링크가 있다: {}",
            from.display()
        ))
        .with_text("fs.link-loop", [("path", from.display().to_string())]));
    }
    above.push(real);
    for e in std::fs::read_dir(&from)? {
        let e = e?;
        walk(e.path(), join(&to, e.file_name()), above, out)?;
    }
    above.pop();
    Ok(())
}

async fn send(dest: &Dest<'_, impl Door>, from: &Path, mut params: Value) -> AppResult<Value> {
    let f = tokio::fs::File::open(from).await?;
    let meta = f.metadata().await?;
    params["size"] = json!(meta.len());
    params["mode"] = json!(crate::platform::fs::mode(&meta));
    wire::upload(dest.door, dest.me, params, f).await
}

/// 원격의 임시 폴더로 올린다. 놓인 경로를 돌려준다.
pub async fn to_temp(dest: &Dest<'_, impl Door>, source: &Path) -> AppResult<Value> {
    let name = source.file_name().unwrap_or_default().to_string_lossy();
    Ok(send(dest, source, json!({ "name": name })).await?["path"].take())
}

/// 원격 폴더 `dir`로 올려 복사한다. 있던 이름이면 `replace`가 아닐 때 아무것도 올리지 않고 `invalid`(`data.reason: 'exists'`)다.
pub async fn into_dir(
    dest: &Dest<'_, impl Door>,
    sources: Vec<PathBuf>,
    dir: &Path,
    replace: bool,
) -> AppResult<()> {
    let there = dest
        .caller
        .call("fs_list", json!({ "dir": dir }), None)
        .await?;
    let has = |name: &str| {
        there
            .as_array()
            .is_some_and(|l| l.iter().any(|e| e["name"] == name))
    };
    let names: Vec<String> = sources
        .iter()
        .filter_map(|s| Some(s.file_name()?.to_string_lossy().into_owned()))
        .collect();
    let taken: Vec<&String> = names.iter().filter(|n| has(n)).collect();
    if !taken.is_empty() && !replace {
        return Err(AppError::invalid("이미 같은 이름이 있다")
            .with_text(
                "fs.exists",
                [(
                    "path",
                    taken
                        .iter()
                        .map(|n| n.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                )],
            )
            .with_data(json!({ "reason": "exists", "names": taken })));
    }
    // 모두 임시 이름으로 올린 뒤에 자리를 바꾼다. 도중에 실패하면 있던 것은 그대로다.
    let mut parts = vec![];
    let mut put = Ok(());
    for s in sources {
        let name = s.file_name().unwrap_or_default().to_os_string();
        let part = join(
            dir,
            format!(".ergane-{}.part", ergane_platform::random::hex(8)?),
        );
        parts.push((part.clone(), join(dir, name)));
        put = send_tree(dest, s, part).await;
        if put.is_err() {
            break;
        }
    }
    let mut left = parts.iter();
    if put.is_ok() {
        for (part, to) in left.by_ref() {
            put = settle(
                dest,
                part,
                to,
                to.file_name().is_some_and(|n| has(&n.to_string_lossy())),
            )
            .await;
            if put.is_err() {
                discard(dest, part).await;
                break;
            }
        }
    }
    for (part, _) in left {
        discard(dest, part).await;
    }
    put
}

/// 다 올린 것을 제자리로 옮긴다. 있던 것은 휴지통으로 보낸다.
async fn settle(dest: &Dest<'_, impl Door>, part: &Path, to: &Path, taken: bool) -> AppResult<()> {
    if taken {
        let params = json!({ "path": to });
        dest.caller.call("fs_trash", params, None).await?;
    }
    let params = json!({ "from": part, "to": to });
    dest.caller.call("fs_rename", params, None).await?;
    Ok(())
}

/// 올리다 만 것을 치운다. 파일은 받는 쪽이 스스로 지우므로 없을 수 있다.
async fn discard(dest: &Dest<'_, impl Door>, part: &Path) {
    let params = json!({ "path": part });
    let _ = dest.caller.call("part.remove", params, None).await;
}

async fn send_tree(dest: &Dest<'_, impl Door>, from: PathBuf, to: PathBuf) -> AppResult<()> {
    let items = tokio::task::spawn_blocking(move || {
        let mut out = vec![];
        walk(from, to, &mut vec![], &mut out).map(|()| out)
    })
    .await
    .map_err(|e| AppError::external(crate::error::IO, e.to_string()))??;
    for i in items {
        if i.is_dir {
            let params = json!({ "path": i.to, "isDir": true });
            dest.caller.call("fs_create", params, None).await?;
        } else {
            send(dest, &i.from, json!({ "path": i.to })).await?;
        }
    }
    Ok(())
}
