// 컴파일 시점에 두 값을 박는다.
// - 버전: 빌드 스크립트(scripts/build-core.mjs)가 AGENTBRIDGE_BUILD_VERSION으로 넘긴 값. 없으면(cargo만 돌린 빌드)
//   패키지 버전 + `+dev.local`이라 배포 semver와 같은 값이 되지 않는다.
// - 짚기 스크립트: packages/ui가 번들한 dist/picker.js. 아직 번들하지 않았으면 빈 파일을 넣는다
//   (cargo만 돌리는 시험이 Node 빌드에 묶이지 않게 한다. 배포 빌드는 build-core.mjs가 먼저 번들한다).
// - 업데이트 안내 문서: whats-new/<제품>/<버전>/ 아래 파일 전부(spec/02 2.10절, 제품은 extension · desktop). 목록을 OUT_DIR/whats_new.rs로 만든다.
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=AGENTBRIDGE_BUILD_VERSION");
    let version = std::env::var("AGENTBRIDGE_BUILD_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| {
            format!(
                "{}+dev.local",
                std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION")
            )
        });
    println!("cargo:rustc-env=AGENTBRIDGE_VERSION={version}");

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let picker = manifest.join("../../packages/ui/dist/picker.js");
    println!("cargo:rerun-if-changed={}", picker.display());
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("picker.js");
    let body = std::fs::read(&picker).unwrap_or_default();
    std::fs::write(&out, body).expect("write picker.js");

    write_whats_new(
        &manifest.join("whats-new"),
        &PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")),
    );
}

/// 폴더 안의 하위 폴더(이름순). 폴더가 없으면 비었다.
fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// `DOCS: &[("<제품>/<버전>", &[(파일 이름, 내용)])]`. 폴더가 없으면 빈 목록이다.
fn write_whats_new(dir: &Path, out: &Path) {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut src = String::from("pub static DOCS: &super::Docs = &[\n");
    let versions: Vec<(String, PathBuf)> = subdirs(dir)
        .into_iter()
        .flat_map(|product| {
            println!("cargo:rerun-if-changed={}", product.display());
            let p = product
                .file_name()
                .expect("product dir name")
                .to_string_lossy()
                .into_owned();
            subdirs(&product).into_iter().map(move |v| (p.clone(), v))
        })
        .collect();
    for (product, v) in versions {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&v)
            .expect("read whats-new version dir")
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && !p
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            })
            .collect();
        files.sort();
        let name = |p: &Path| {
            p.file_name()
                .expect("file name")
                .to_string_lossy()
                .into_owned()
        };
        writeln!(src, "    ({:?}, &[", format!("{product}/{}", name(&v))).unwrap();
        for f in files {
            writeln!(
                src,
                "        ({:?}, include_bytes!({:?})),",
                name(&f),
                f.display().to_string()
            )
            .unwrap();
        }
        src.push_str("    ]),\n");
    }
    src.push_str("];\n");
    std::fs::write(out.join("whats_new.rs"), src).expect("write whats_new.rs");
}
