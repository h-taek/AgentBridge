//! 이 기기의 파일을 원격 기기로 올려 복사하기(spec/02 6.12절). 거절의 모양은 이 기기 안의 복사(`fs_copy`)와 같다.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::wire::{self, Caller, Hello};
use crate::error::{AppError, AppResult};

pub struct Dest<'a> {
    pub caller: &'a Caller,
    pub sock: &'a Path,
    pub me: &'a Hello,
}

/// 올릴 것 하나: 이 기기의 경로와 놓을 자리(`dir` 아래의 상대 경로).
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
        )));
    }
    above.push(real);
    for e in std::fs::read_dir(&from)? {
        let e = e?;
        walk(e.path(), to.join(e.file_name()), above, out)?;
    }
    above.pop();
    Ok(())
}

async fn send(dest: &Dest<'_>, from: &Path, mut params: Value) -> AppResult<Value> {
    let f = tokio::fs::File::open(from).await?;
    let meta = f.metadata().await?;
    params["size"] = json!(meta.len());
    params["mode"] = json!(meta.permissions().mode() & 0o777);
    wire::upload(dest.sock, dest.me, params, f).await
}

/// 원격의 임시 폴더로 올린다. 놓인 경로를 돌려준다.
pub async fn to_temp(dest: &Dest<'_>, source: &Path) -> AppResult<Value> {
    let name = source.file_name().unwrap_or_default().to_string_lossy();
    Ok(send(dest, source, json!({ "name": name })).await?["path"].take())
}

/// 원격 폴더 `dir`로 올려 복사한다. 있던 이름이면 `replace`가 아닐 때 아무것도 올리지 않고 `invalid`(`data.reason: 'exists'`)다.
pub async fn into_dir(
    dest: &Dest<'_>,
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
            .with_data(json!({ "reason": "exists", "names": taken })));
    }
    // 올릴 것을 모두 읽을 수 있는지 본 뒤에 있던 것을 치운다.
    let items = tokio::task::spawn_blocking(move || -> AppResult<Vec<Item>> {
        let mut out = vec![];
        for s in sources {
            let name = PathBuf::from(s.file_name().unwrap_or_default());
            walk(s, name, &mut vec![], &mut out)?;
        }
        Ok(out)
    })
    .await
    .map_err(|e| AppError::new(crate::error::IO, e.to_string()))??;
    for n in taken {
        let path = dir.join(n);
        dest.caller
            .call("fs_trash", json!({ "path": path }), None)
            .await?;
    }
    for i in items {
        let to = dir.join(&i.to);
        if i.is_dir {
            let params = json!({ "path": to, "isDir": true });
            dest.caller.call("fs_create", params, None).await?;
        } else {
            send(dest, &i.from, json!({ "path": to })).await?;
        }
    }
    Ok(())
}
