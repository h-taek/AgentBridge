// 컴파일 시점에 두 값을 박는다.
// - 버전: 빌드 스크립트(scripts/build-core.mjs)가 AGENTBRIDGE_BUILD_VERSION으로 넘긴 값. 없으면(cargo만 돌린 빌드)
//   패키지 버전 + `+dev.local`이라 배포 semver와 같은 값이 되지 않는다.
// - 짚기 스크립트: packages/ui가 번들한 dist/picker.js. 아직 번들하지 않았으면 빈 파일을 넣는다
//   (cargo만 돌리는 시험이 Node 빌드에 묶이지 않게 한다. 배포 빌드는 build-core.mjs가 먼저 번들한다).
use std::path::PathBuf;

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
}
