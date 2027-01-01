//! 커널 찾기(spec/02 6.3절 노트북 탭: 사용자 Python 환경의 Jupyter 커널). 두 곳에서 찾는다.
//! - 설치된 커널 정의(kernelspec): Jupyter 데이터 폴더들의 `kernels/<이름>/kernel.json`.
//! - Python 환경: 노트북 폴더 위의 `.venv`·`venv`와 로그인 셸 PATH의 파이썬. `ipykernel`이 들어 있으면
//!   `python -m ipykernel_launcher -f {connection_file}`로 띄운다(VS Code Jupyter가 환경을 커널로 보이는 것과 같다).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::platform::kernel as platform;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KernelSpec {
    /// 고르는 열쇠(kernelspec 이름 또는 `python:<경로>`).
    pub name: String,
    pub display: String,
    pub language: String,
    pub argv: Vec<String>,
    /// kernelspec 이름(노트북 메타데이터 `kernelspec.name`과 맞춰 고른다). 환경에서 만든 것은 `python3`.
    pub spec_name: String,
}

/// kernelspec 폴더 하나(`<이름>/kernel.json`)를 읽는다.
pub fn read_spec(dir: &Path) -> Option<KernelSpec> {
    let name = dir.file_name()?.to_string_lossy().into_owned();
    let v: Value = serde_json::from_slice(&std::fs::read(dir.join("kernel.json")).ok()?).ok()?;
    let argv: Vec<String> = v["argv"]
        .as_array()?
        .iter()
        .map(|a| a.as_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    if argv.is_empty() {
        return None;
    }
    Some(KernelSpec {
        display: v["display_name"].as_str().unwrap_or(&name).to_owned(),
        language: v["language"].as_str().unwrap_or("").to_owned(),
        argv,
        spec_name: name.clone(),
        name,
    })
}

/// Jupyter 데이터 폴더의 `kernels` 아래(`JUPYTER_PATH` + 운영체제의 기본 자리).
pub fn spec_dirs(home: &Path, env: impl Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let listed = env("JUPYTER_PATH").unwrap_or_default();
    std::env::split_paths(&listed)
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join("kernels"))
        .chain(platform::spec_dirs(home, env))
        .collect()
}

pub fn installed(dirs: &[PathBuf]) -> Vec<KernelSpec> {
    let mut out: Vec<KernelSpec> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut found: Vec<KernelSpec> = entries
            .flatten()
            .filter_map(|e| read_spec(&e.path()))
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        for s in found {
            // 앞 폴더가 이긴다(Jupyter와 같다).
            if !out.iter().any(|o| o.name == s.name) {
                out.push(s);
            }
        }
    }
    out
}

/// 노트북 폴더부터 위로 올라가며 `.venv`·`venv`의 python, 그 뒤 PATH의 python.
pub fn python_candidates(start: &Path, path_var: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in start.ancestors() {
        for venv in [".venv", "venv"] {
            let py = dir.join(venv).join(platform::VENV_PYTHON);
            if py.exists() {
                out.push(py);
            }
        }
    }
    for dir in std::env::split_paths(path_var).filter(|d| !d.as_os_str().is_empty()) {
        let py = dir.join(platform::PYTHON);
        if py.exists() && !out.contains(&py) {
            out.push(py);
        }
    }
    out
}

/// ipykernel이 든 Python 환경을 커널로.
pub fn from_python(python: &Path) -> KernelSpec {
    let shown = ergane_platform::path::native(python)
        .to_string_lossy()
        .into_owned();
    KernelSpec {
        name: format!("python:{shown}"),
        display: format!("Python ({shown})"),
        language: "python".into(),
        argv: vec![
            shown,
            "-m".into(),
            "ipykernel_launcher".into(),
            "-f".into(),
            "{connection_file}".into(),
        ],
        spec_name: "python3".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 설치된 커널 정의를 못 읽거나(argv · 표시 이름), 같은 이름이 여러 데이터 폴더에 있을 때 뒤 폴더 것을 쓰거나,
    // argv가 없는 깨진 정의를 목록에 올린다. 기대값 출처: Jupyter kernelspec 형식(kernel.json)과 '앞 폴더 우선' 규칙.
    #[test]
    fn reads_specs_first_folder_wins_and_skips_broken_ones() {
        let d = tempfile::tempdir().unwrap();
        let put = |root: &str, name: &str, body: &str| {
            let dir = d.path().join(root).join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("kernel.json"), body).unwrap();
        };
        put(
            "a",
            "py",
            r#"{"argv":["/a/python","-f","{connection_file}"],"display_name":"A","language":"python"}"#,
        );
        put(
            "b",
            "py",
            r#"{"argv":["/b/python"],"display_name":"B","language":"python"}"#,
        );
        put("b", "broken", r#"{"display_name":"X"}"#);
        let specs = installed(&[d.path().join("a"), d.path().join("b")]);
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].display, "A");
        assert_eq!(specs[0].argv[0], "/a/python");
    }

    // 잡는 결함: 프로젝트의 가상 환경(.venv)을 못 찾아 시스템 Python으로 커널을 띄워 프로젝트 패키지를 못 불러온다.
    #[test]
    fn finds_a_project_venv_above_the_notebook_before_path() {
        let d = tempfile::tempdir().unwrap();
        let py = d.path().join(".venv").join(platform::VENV_PYTHON);
        std::fs::create_dir_all(py.parent().unwrap()).unwrap();
        std::fs::write(&py, "").unwrap();
        let bin = d.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join(platform::PYTHON), "").unwrap();
        let found = python_candidates(&d.path().join("notes/sub"), bin.to_str().unwrap());
        assert_eq!(found, vec![py, bin.join(platform::PYTHON)]);
    }
}
