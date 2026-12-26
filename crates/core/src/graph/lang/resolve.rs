//! import가 가리키는 파일 찾기. 언어의 규칙대로 워크스페이스 안의 파일만 찾는다.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{Import, Imports, Lang, Source, source_of};

/// import를 풀 때 보는 저장소의 모양. 경로는 모두 워크스페이스 기준이고 구분은 `/`다.
#[derive(Default)]
pub struct Layout {
    files: HashSet<String>,
    by_name: HashMap<String, Vec<String>>,
    by_dir: HashMap<String, Vec<String>>,
    /// (언어 묶음, 패키지) → 파일.
    packages: HashMap<(&'static str, String), Vec<String>>,
    /// Cargo 크레이트 이름(`-`는 `_`) → `src` 폴더.
    crates: HashMap<String, String>,
    /// npm 패키지 이름 → (폴더, package.json).
    npm: HashMap<String, (String, Value)>,
    /// tsconfig가 있는 폴더 → 그 `paths`.
    ts_paths: HashMap<String, TsPaths>,
    /// Go 모듈 경로 → 폴더.
    go: Vec<(String, String)>,
    /// Dart 패키지 이름 → 폴더.
    dart: HashMap<String, String>,
    /// `Package.swift`에 적힌 모듈 이름 → 폴더.
    swift: Vec<(String, String)>,
    /// `DESCRIPTION`이 있는 R 패키지의 (폴더, 이름).
    r: Vec<(String, String)>,
    /// `.csproj`가 있는 폴더.
    projects: Vec<String>,
    /// 프로젝트 파일에 적은 C#의 전역 `using`: (폴더, 이름공간). 그 폴더 아래의 모든 파일에 적은 것과 같다.
    usings: Vec<(String, String)>,
    /// Rust 파일 → 거기서 `mod x;`로 선언한 모듈.
    pub mods: HashMap<String, HashSet<String>>,
    /// Rust의 `#[path = "x.rs"] mod m;`: 적은 파일 → 모듈의 이름 → 가리킨 파일.
    placed: HashMap<String, HashMap<String, String>>,
    /// 가리킨 파일 → 적은 파일과 모듈의 이름.
    placed_by: HashMap<String, (String, String)>,
    /// C 계열 구현 파일 → 넣은 헤더의 파일 이름.
    pub headers: HashMap<String, HashSet<String>>,
}

struct TsPaths {
    /// `baseUrl`을 적었으면 별칭이 아닌 경로도 거기서 찾는다.
    from_base: bool,
    base: String,
    /// (별칭 무늬, 가리키는 경로들).
    aliases: Vec<(String, Vec<String>)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub files: Vec<String>,
    /// 파일(모듈) 뒤에 남은 이름들. `crate::util::Paths::new`가 `util.rs`로 풀리면 `["Paths", "new"]`.
    pub rest: Vec<String>,
}

/// 저장소에서 내용까지 읽어 `Layout::new`에 넘길 파일인가.
pub fn is_manifest(path: &str) -> bool {
    let name = file_name(path);
    matches!(
        name,
        "Cargo.toml"
            | "package.json"
            | "jsconfig.json"
            | "go.mod"
            | "pubspec.yaml"
            | "DESCRIPTION"
            | "Package.swift"
            | "Directory.Build.props"
    ) || name.ends_with(".csproj")
        || (name.starts_with("tsconfig") && name.ends_with(".json"))
}

impl Layout {
    /// `files`는 색인하는 파일 전부, `manifests`는 `is_manifest`인 파일의 (경로, 내용),
    /// `packages`는 (파일, 언어 묶음, 패키지).
    pub fn new(
        files: impl IntoIterator<Item = String>,
        manifests: &[(String, String)],
        packages: impl IntoIterator<Item = (String, &'static str, String)>,
    ) -> Layout {
        let mut l = Layout::default();
        for f in files {
            l.by_name
                .entry(file_name(&f).to_owned())
                .or_default()
                .push(f.clone());
            l.by_dir
                .entry(dir_of(&f).to_owned())
                .or_default()
                .push(f.clone());
            l.files.insert(f);
        }
        l.by_name
            .values_mut()
            .chain(l.by_dir.values_mut())
            .for_each(|v| v.sort());
        for (f, family, p) in packages {
            l.packages.entry((family, p)).or_default().push(f);
        }
        l.packages.values_mut().for_each(|v| v.sort());
        for (path, text) in manifests {
            l.manifest(path, text, manifests);
        }
        l.go.sort_by_key(|(m, _)| std::cmp::Reverse(m.len()));
        l
    }

    fn manifest(&mut self, path: &str, text: &str, all: &[(String, String)]) {
        let dir = dir_of(path).to_owned();
        match file_name(path) {
            "Cargo.toml" => {
                let mut section = "";
                let (mut package, mut lib, mut root) = (None, None, None);
                for line in text.lines().map(str::trim) {
                    if line.starts_with('[') {
                        section = line;
                    } else if let Some(v) = toml_str(line, "path").filter(|_| section == "[lib]") {
                        root = Some(v);
                    } else if let Some(v) = toml_str(line, "name") {
                        match section {
                            "[package]" => package = Some(v),
                            "[lib]" => lib = Some(v),
                            _ => {}
                        }
                    }
                }
                if let Some(n) = lib.or(package) {
                    let file = root.unwrap_or("src/lib.rs");
                    self.crates.insert(
                        n.replace('-', "_"),
                        join(&dir, file.trim_start_matches("./")),
                    );
                }
            }
            "go.mod" => {
                let module = text.lines().find_map(|l| l.trim().strip_prefix("module "));
                if let Some(m) = module {
                    // `module "example.com/app" // 설명`
                    let m = m.split("//").next().unwrap_or(m);
                    let m = m.trim().trim_matches(['"', '`']).to_owned();
                    self.go.push((m, dir));
                }
            }
            "pubspec.yaml" => {
                if let Some(n) = text.lines().find_map(|l| l.strip_prefix("name:")) {
                    self.dart
                        .insert(n.trim().trim_matches(['"', '\'']).to_owned(), dir);
                }
            }
            name if name.ends_with(".csproj") || name == "Directory.Build.props" => {
                // `Alias`나 `Static`을 적은 것은 이름공간을 여는 것이 아니다.
                let all = text.split("<Using ").skip(1);
                let all = all.filter_map(|u| u.split('>').next());
                let all = all.filter(|u| !u.contains("Alias=") && !u.contains("Static="));
                let named =
                    all.filter_map(|u| u.split("Include=").nth(1)?.split(['"', '\'']).nth(1));
                let spaces = named.flat_map(|n| n.split(';')).map(str::trim);
                self.usings
                    .extend(spaces.map(|s| (dir.clone(), s.to_owned())));
                if name.ends_with(".csproj") {
                    self.projects.push(dir);
                }
            }
            "DESCRIPTION" => {
                let name = text.lines().find_map(|l| l.strip_prefix("Package:"));
                self.r.push((dir, name.unwrap_or("").trim().to_owned()));
            }
            "Package.swift" => {
                for one in text.split("arget(").skip(1).map(enclosed) {
                    let value = |key: &str| {
                        let v = one[one.find(key)? + key.len()..]
                            .trim_start()
                            .strip_prefix('"')?;
                        v.split('"').next()
                    };
                    if let (Some(name), Some(path)) = (value("name:"), value("path:")) {
                        self.swift.push((name.to_owned(), join(&dir, path)));
                    }
                }
            }
            "package.json" => {
                if let Ok(v) = serde_json::from_str::<Value>(text)
                    && let Some(n) = v["name"].as_str()
                {
                    self.npm.insert(n.to_owned(), (dir, v.clone()));
                }
            }
            _ => {
                // `extends`로 이어받은 설정까지 본다. 가까운 것이 이긴다.
                let (mut base, mut from_base, mut aliases) = (dir.clone(), false, Vec::new());
                let (mut at, mut text) = (path.to_owned(), text);
                for _ in 0..5 {
                    let Ok(v) = serde_json::from_str::<Value>(&strip_jsonc(text)) else {
                        break;
                    };
                    let options = &v["compilerOptions"];
                    let here = dir_of(&at).to_owned();
                    if let Some(b) = options["baseUrl"].as_str().filter(|_| !from_base) {
                        (base, from_base) = (join(&here, b), true);
                    }
                    if let Some(paths) = options["paths"].as_object().filter(|_| aliases.is_empty())
                    {
                        if !from_base {
                            base = here.clone();
                        }
                        aliases = paths
                            .iter()
                            .map(|(k, to)| {
                                let to = to.as_array().into_iter().flatten();
                                (
                                    k.clone(),
                                    to.filter_map(|t| t.as_str().map(str::to_owned)).collect(),
                                )
                            })
                            .collect::<Vec<(String, Vec<String>)>>();
                    }
                    let Some(up) = v["extends"].as_str().filter(|e| e.starts_with('.')) else {
                        break;
                    };
                    let up = join(&here, up);
                    let up = if up.ends_with(".json") {
                        up
                    } else {
                        format!("{up}.json")
                    };
                    let Some((p, t)) = all.iter().find(|(p, _)| *p == up) else {
                        break;
                    };
                    (at, text) = (p.clone(), t);
                }
                // 별칭이 그대로 맞는 것, `*` 앞이 긴 것 순으로 본다.
                aliases.sort_by_key(|(k, _)| {
                    let star = k.find('*');
                    (star.is_some(), std::cmp::Reverse(star.unwrap_or(0)))
                });
                if !aliases.is_empty() || from_base {
                    // `tsconfig.app.json`처럼 나눠 적은 설정이 여럿이면 별칭을 적은 것이 이긴다.
                    let old = self
                        .ts_paths
                        .get(&dir)
                        .is_some_and(|o| !o.aliases.is_empty());
                    if !old || file_name(path) == "tsconfig.json" && !aliases.is_empty() {
                        self.ts_paths.insert(
                            dir,
                            TsPaths {
                                from_base,
                                base,
                                aliases,
                            },
                        );
                    }
                }
            }
        }
    }

    /// 이름이 `name`인 R 패키지의 파일들. `from`이 든 패키지가 먼저다.
    pub fn r_package(&self, name: &str) -> Vec<String> {
        let dir = self
            .r
            .iter()
            .find(|(_, n)| n == name)
            .map(|(d, _)| join(d, "R"));
        dir.map(|d| {
            self.siblings(&d, "R")
                .chain(self.siblings(&d, "r"))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
    }

    /// 저장소에 있는 Rust 크레이트의 이름인가.
    pub fn is_crate(&self, name: &str) -> bool {
        self.crates.contains_key(name)
    }

    /// 이 파일에 걸리는, 프로젝트 파일에 적은 `using`.
    pub fn usings(&self, from: &str) -> impl Iterator<Item = Import> {
        let inside = |d: &str| d.is_empty() || from.starts_with(&format!("{d}/"));
        let all = self.usings.iter().filter(move |(d, _)| inside(d));
        all.map(|(_, path)| Import {
            path: path.clone(),
            open: true,
            global: true,
            ..Import::default()
        })
    }

    /// 파일이 든 C# 프로젝트의 폴더. 프로젝트 파일이 없으면 저장소 전체다.
    pub fn project(&self, from: &str) -> &str {
        let inside = |d: &&String| d.is_empty() || from.starts_with(&format!("{d}/"));
        self.projects
            .iter()
            .filter(inside)
            .max_by_key(|d| d.len())
            .map_or("", String::as_str)
    }

    /// `from` 파일의 import를 파일로 푼다. 워크스페이스 밖이면 `None`.
    pub fn resolve(&self, lang: &Lang, from: &str, import: &Import) -> Option<Target> {
        let path = import.path.as_str();
        let files = |files: Vec<String>| {
            let rest = import.item.iter().cloned().collect();
            (!files.is_empty()).then_some(Target { files, rest })
        };
        let near = join(dir_of(from), path);
        if !import.file.is_empty() {
            let each = import.file.iter();
            return files(
                each.flat_map(|(f, _)| self.first([join(dir_of(from), f)]))
                    .collect(),
            );
        }
        match lang.imports {
            Imports::Js => files(self.js(from, path).into_iter().collect()),
            Imports::Python => self.python(from, path),
            Imports::Rust => self.rust(from, path),
            Imports::Go => {
                let dir = self.go.iter().find_map(|(m, dir)| {
                    let rest = path.strip_prefix(m.as_str())?;
                    (rest.is_empty() || rest.starts_with('/'))
                        .then(|| join(dir, rest.trim_start_matches('/')))
                })?;
                files(
                    self.siblings(&dir, "go")
                        .filter(|f| !f.ends_with("_test.go"))
                        .cloned()
                        .collect(),
                )
            }
            Imports::Package if path.starts_with("./") => {
                files(self.first([near, path[2..].to_owned()]))
            }
            Imports::Package => {
                let segs: Vec<&str> = path.split('.').collect();
                (1..=segs.len()).rev().find_map(|n| {
                    let files = self.packages.get(&(lang.family, segs[..n].join(".")))?;
                    Some(Target {
                        files: files.clone(),
                        rest: owned(&segs[n..]),
                    })
                })
            }
            Imports::Swift => {
                if let Some((_, dir)) = self.swift.iter().find(|(n, _)| n == path) {
                    return files(self.under(dir, "swift"));
                }
                let dir = format!("Sources/{path}/");
                let in_module = |f: &&String| {
                    f.ends_with(".swift")
                        && !f.contains(".docc/")
                        && (f.starts_with(&dir) || f.contains(&format!("/{dir}")))
                };
                let mut v: Vec<String> = self.files.iter().filter(in_module).cloned().collect();
                v.sort();
                files(v)
            }
            Imports::Include => {
                let header = self.first([near]).pop().or_else(|| {
                    self.by_suffix(from, path)
                        .filter(|_| !STANDARD.contains(&path))
                        // Xcode의 프레임워크는 헤더를 어느 폴더에 두든 `<이름/헤더.h>`로 넣는다.
                        .or_else(|| {
                            let (_, name) = path
                                .rsplit_once('/')
                                .filter(|(f, _)| !f.contains(['/', '.']))?;
                            let apple = [".m", ".mm", ".h"].iter().any(|e| from.ends_with(e));
                            nearest(from, self.by_name.get(name).filter(|_| apple)?.iter()).cloned()
                        })
                })?;
                // 선언은 헤더에, 정의는 이름이 같은 구현 파일에 있다. 옆에 없으면 그 헤더를 넣은 것 가운데 가까운 것이다.
                let stem = header.rsplit_once('.').map_or(header.as_str(), |(s, _)| s);
                let name = file_name(stem);
                const EXTS: [&str; 6] = ["c", "cc", "cpp", "cxx", "m", "mm"];
                let mut all = vec![header.clone()];
                let beside = EXTS
                    .iter()
                    .map(|e| format!("{stem}.{e}"))
                    .filter(|f| self.files.contains(f));
                all.extend(beside);
                if all.len() == 1 && !EXTS.iter().any(|e| header.ends_with(&format!(".{e}"))) {
                    let includes = |f: &&String| {
                        self.headers
                            .get(*f)
                            .is_some_and(|h| h.contains(file_name(&header)))
                    };
                    let far = EXTS
                        .iter()
                        .filter_map(|e| self.by_name.get(&format!("{name}.{e}")))
                        .flatten()
                        .filter(includes);
                    all.extend(nearest(&header, far).cloned());
                }
                files(all)
            }
            Imports::Ruby => {
                let file = if path.ends_with(".rb") {
                    path.to_owned()
                } else {
                    format!("{path}.rb")
                };
                match file.strip_prefix("./") {
                    Some(_) => files(self.first([join(dir_of(from), &file)])),
                    None => files(self.by_suffix(from, &file).into_iter().collect()),
                }
            }
            Imports::Lua => {
                let p = path.replace('.', "/");
                // Neovim은 `lua` 폴더에서 찾는다. `plugin/x.lua`는 `require "x"`가 아니다.
                let tails = [
                    format!("lua/{p}.lua"),
                    format!("lua/{p}/init.lua"),
                    format!("{p}.lua"),
                    format!("{p}/init.lua"),
                ];
                files(
                    tails
                        .iter()
                        .find_map(|f| self.by_suffix(from, f))
                        .into_iter()
                        .collect(),
                )
            }
            Imports::Dart => match path.strip_prefix("package:") {
                Some(p) => {
                    let (name, rest) = p.split_once('/')?;
                    files(self.first([join(&join(self.dart.get(name)?, "lib"), rest)]))
                }
                // `lib` 안의 파일은 `package:`로 불리므로 `..`이 `lib` 밖으로 나가지 못한다.
                None => {
                    let out = from.rfind("/lib/").map(|i| i + 4);
                    let out = out.or(from.starts_with("lib/").then_some(3));
                    let near = match out.map(|i| (&from[..i], &from[i + 1..])) {
                        Some((lib, rest)) if !near.starts_with(&format!("{lib}/")) => {
                            let kept = join(dir_of(rest), path);
                            join(lib, kept.trim_start_matches("../"))
                        }
                        _ => near,
                    };
                    files(self.first([near]))
                }
            },
            Imports::Path => files(self.first([near, join("", path)])),
        }
    }

    /// import 없이도 보이는 다른 파일. 같은 패키지(폴더·모듈)의 파일들이다.
    pub fn implicit(&self, lang: &Lang, from: &str, package: Option<&str>) -> Vec<String> {
        match lang.imports {
            Imports::Go => {
                // 시험 파일의 것은 시험에서만 보인다.
                let test = from.ends_with("_test.go");
                self.siblings(dir_of(from), "go")
                    .filter(|f| test || !f.ends_with("_test.go"))
                    .cloned()
                    .collect()
            }
            Imports::Package => {
                let Some(p) = package else { return Vec::new() };
                let mut v = self.package(lang, p).to_vec();
                // C#은 바깥 이름공간의 것도 보인다.
                let mut outer = p;
                while let Some((o, _)) = outer.rsplit_once('.').filter(|_| lang.name == "csharp") {
                    v.extend_from_slice(self.package(lang, o));
                    outer = o;
                }
                v
            }
            Imports::Path => {
                // R 패키지의 파일은 서로와, 시험에서도 보인다.
                let root = self
                    .r
                    .iter()
                    .filter(|(d, _)| d.is_empty() || from.starts_with(&format!("{d}/")))
                    .max_by_key(|(d, _)| d.len());
                root.filter(|_| lang.name == "r")
                    .map(|(d, _)| {
                        let dir = join(d, "R");
                        let mut all: Vec<String> = self
                            .siblings(&dir, "R")
                            .chain(self.siblings(&dir, "r"))
                            .cloned()
                            .collect();
                        // testthat은 시험을 돌리기 전에 도우미 파일을 먼저 읽는다.
                        let tests = join(d, "tests/testthat");
                        if from.starts_with(&format!("{tests}/")) {
                            let ready = |f: &&String| {
                                ["helper", "setup"]
                                    .iter()
                                    .any(|w| file_name(f).starts_with(w))
                            };
                            all.extend(self.siblings(&tests, "R").filter(ready).cloned());
                        }
                        all
                    })
                    .unwrap_or_default()
            }
            // 문서에 넣은 보기 코드는 저마다 따로다.
            Imports::Swift if from.contains(".docc/") => Vec::new(),
            Imports::Swift => {
                let inside = |d: &str| from.starts_with(&format!("{d}/"));
                if let Some((_, dir)) = self
                    .swift
                    .iter()
                    .filter(|(_, d)| inside(d))
                    .max_by_key(|(_, d)| d.len())
                {
                    return self.under(dir, "swift");
                }
                // `Sources/<모듈>/`이 있으면 그 모듈, 없으면(Xcode 프로젝트) 맨 위 폴더를 모듈로 본다.
                let end = ["Sources/", "Tests/"]
                    .iter()
                    .find_map(|w| from.find(w).map(|i| i + w.len()))
                    .and_then(|s| from[s..].find('/').map(|i| s + i))
                    .or_else(|| from.find('/'));
                let module = &from[..end.map_or(0, |i| i + 1)];
                let mut v: Vec<String> = self
                    .files
                    .iter()
                    .filter(|f| {
                        f.starts_with(module) && f.ends_with(".swift") && !f.contains(".docc/")
                    })
                    .cloned()
                    .collect();
                v.sort();
                v
            }
            _ => Vec::new(),
        }
    }

    fn under(&self, dir: &str, ext: &str) -> Vec<String> {
        let (dir, ext) = (format!("{dir}/"), format!(".{ext}"));
        let mut v: Vec<String> = self
            .files
            .iter()
            .filter(|f| f.starts_with(&dir) && f.ends_with(&ext) && !f.contains(".docc/"))
            .cloned()
            .collect();
        v.sort();
        v
    }

    /// 패키지(이름공간)의 파일들.
    pub fn package(&self, lang: &Lang, name: &str) -> &[String] {
        self.packages
            .get(&(lang.family, name.to_owned()))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn siblings<'a>(&'a self, dir: &str, ext: &'a str) -> impl Iterator<Item = &'a String> {
        let files = self.by_dir.get(dir).map(Vec::as_slice).unwrap_or_default();
        files
            .iter()
            .filter(move |f| f.rsplit_once('.').is_some_and(|(_, e)| e == ext))
    }

    fn first(&self, candidates: impl IntoIterator<Item = String>) -> Vec<String> {
        candidates
            .into_iter()
            .find(|c| self.files.contains(c))
            .into_iter()
            .collect()
    }

    /// 경로 꼬리가 맞는 파일 가운데 `from`에서 가장 가까운 것. 거리가 같으면 고르지 않는다.
    fn by_suffix(&self, from: &str, suffix: &str) -> Option<String> {
        let suffix = suffix.trim_start_matches("../");
        let tail = format!("/{suffix}");
        let all = self.by_name.get(file_name(suffix))?;
        nearest(
            from,
            all.iter().filter(|f| *f == suffix || f.ends_with(&tail)),
        )
        .cloned()
    }

    /// 상대 경로가 아닌 `path`가 뜻할 수 있는 자리들. 가장 가까운 tsconfig의 `paths`부터다.
    fn aliased(&self, from: &str, path: &str) -> Vec<String> {
        let mut all = Vec::new();
        let mut dir = Some(dir_of(from));
        while let Some(d) = dir {
            if let Some(ts) = self.ts_paths.get(d) {
                for (key, to) in &ts.aliases {
                    let star = match key.split_once('*') {
                        Some((a, b)) => path.strip_prefix(a).and_then(|p| p.strip_suffix(b)),
                        None => (key == path).then_some(""),
                    };
                    let Some(star) = star else {
                        continue;
                    };
                    all.extend(to.iter().map(|t| join(&ts.base, &t.replace('*', star))));
                }
                if ts.from_base {
                    all.push(join(&ts.base, path));
                }
            }
            dir = (!d.is_empty()).then(|| dir_of(d));
        }
        all
    }

    /// `import.meta.glob`의 무늬에 맞는 파일. `/`로 시작하면 이 파일이 든 패키지 폴더가 기준이다(Vite의 프로젝트 폴더).
    pub fn glob(&self, from: &str, globs: &[String]) -> Vec<String> {
        let under = |dir: &str, rest: &str| match dir {
            "" => rest.to_owned(),
            d => format!("{}/{rest}", globset::escape(d)),
        };
        let place = |glob: &str| -> Vec<String> {
            if let Some(rest) = glob.strip_prefix('/') {
                let dirs = self.npm.values().map(|(d, _)| d.as_str());
                let holds = |d: &&str| from.strip_prefix(*d).is_some_and(|r| r.starts_with('/'));
                let dir = dirs.filter(holds).max_by_key(|d| d.len());
                return vec![under(dir.unwrap_or(""), rest)];
            }
            if !glob.starts_with('.') {
                return self.aliased(from, glob);
            }
            let (mut dir, mut rest) = (dir_of(from), glob);
            loop {
                if let Some(r) = rest.strip_prefix("./") {
                    rest = r;
                } else if let Some(r) = rest.strip_prefix("../") {
                    (dir, rest) = (dir_of(dir), r);
                } else {
                    return vec![under(dir, rest)];
                }
            }
        };
        let set = |out: bool| {
            let mut set = globset::GlobSetBuilder::new();
            for g in globs.iter().filter(|g| g.starts_with('!') == out) {
                for p in place(g.trim_start_matches('!')) {
                    let one = globset::GlobBuilder::new(&p)
                        .literal_separator(true)
                        .build();
                    one.into_iter().for_each(|g| {
                        set.add(g);
                    });
                }
            }
            set.build().unwrap_or_default()
        };
        let (yes, no) = (set(false), set(true));
        let hit = |f: &&String| yes.is_match(f) && !no.is_match(f);
        let mut all: Vec<String> = self.files.iter().filter(hit).cloned().collect();
        all.sort();
        all
    }

    fn js(&self, from: &str, path: &str) -> Option<String> {
        // 타입을 적는 언어에서는 선언(`x.d.ts`)이, 아니면 실제로 도는 `x.js`가 먼저다.
        let ext = from.rsplit_once('.').map_or("", |(_, e)| e);
        let typed = matches!(ext, "ts" | "tsx" | "mts" | "cts");
        if path.starts_with('.') {
            let at = join(dir_of(from), path);
            // 폴더를 가리키면 그 폴더의 package.json에 적은 입구다.
            let entry = || {
                let (dir, manifest) = self.npm.values().find(|(d, _)| *d == at)?;
                self.js_entry(typed, dir, manifest)
            };
            return self.js_file(typed, &at).or_else(entry);
        }
        let hit = self.aliased(from, path);
        if let Some(hit) = hit.iter().find_map(|p| self.js_file(typed, p)) {
            return Some(hit);
        }
        // 저장소 안의 다른 패키지.
        let parts = if path.starts_with('@') { 2 } else { 1 };
        let cut = path
            .match_indices('/')
            .nth(parts - 1)
            .map_or(path.len(), |(i, _)| i);
        let (dir, manifest) = self.npm.get(&path[..cut])?;
        let sub = path[cut..].trim_start_matches('/');
        let exports = &manifest["exports"];
        let key = if sub.is_empty() {
            ".".to_owned()
        } else {
            format!("./{sub}")
        };
        // 적힌 것 그대로가 먼저고, 무늬는 `*` 앞이 긴 것이 먼저다. 빌드해야 생기는 파일은 건너뛴다.
        let exact = || self.exported(typed, dir, &exports[&key], "");
        let wild = || {
            let mut all: Vec<_> = exports
                .as_object()?
                .iter()
                .filter_map(|(k, v)| {
                    let (a, b) = k.split_once('*')?;
                    Some((a.len(), key.strip_prefix(a)?.strip_suffix(b)?, v))
                })
                .collect();
            all.sort_by_key(|(n, ..)| std::cmp::Reverse(*n));
            all.iter()
                .find_map(|(_, star, v)| self.exported(typed, dir, v, star))
        };
        let root = sub.is_empty();
        let entry = || self.js_entry(typed, dir, manifest);
        exact()
            .or_else(wild)
            .or_else(|| {
                root.then(|| self.exported(typed, dir, exports, ""))
                    .flatten()
            })
            .or_else(|| root.then(entry).flatten())
            .or_else(|| self.js_file(typed, &join(dir, sub)))
            .or_else(|| self.js_file(typed, &join(&join(dir, "src"), sub)))
    }

    fn js_entry(&self, typed: bool, dir: &str, manifest: &Value) -> Option<String> {
        ["source", "module", "main", "types"]
            .iter()
            .find_map(|k| self.js_file(typed, &join(dir, manifest[*k].as_str()?)))
    }

    /// `exports` 값이 가리키는 파일. 조건이 나뉘어 있으면 소스에 가까운 것부터 보고, 모르는 조건은 뒤에 본다.
    fn exported(&self, typed: bool, dir: &str, v: &Value, star: &str) -> Option<String> {
        if let Some(s) = v.as_str() {
            return self.js_file(typed, &join(dir, &s.replace('*', star)));
        }
        let all = v.as_object()?;
        let known = ["source", "import", "default", "types", "require"];
        let first = known.iter().filter_map(|k| all.get(*k));
        let rest = all
            .iter()
            .filter(|(k, _)| !known.contains(&k.as_str()) && !k.starts_with('.'))
            .map(|(_, v)| v);
        first
            .chain(rest)
            .find_map(|v| self.exported(typed, dir, v, star))
    }

    fn js_file(&self, typed: bool, base: &str) -> Option<String> {
        let exts = if typed {
            ["ts", "tsx", "d.ts", "js", "jsx", "mjs", "cjs", "mts", "cts"]
        } else {
            ["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts", "d.ts"]
        };
        if self.files.contains(base) {
            return Some(base.to_owned());
        }
        // `./x.js`라고 적고 `x.ts`를 뜻하는 것이 TypeScript의 관례다.
        let stem = base
            .rsplit_once('.')
            .filter(|(_, e)| matches!(*e, "js" | "jsx" | "mjs" | "cjs"));
        [Some(base), stem.map(|(s, _)| s)]
            .into_iter()
            .flatten()
            .flat_map(|b| exts.iter().map(move |e| format!("{b}.{e}")))
            .chain(exts.iter().map(|e| join(base, &format!("index.{e}"))))
            .find(|f| self.files.contains(f))
    }

    fn python(&self, from: &str, path: &str) -> Option<Target> {
        let dots = path.len() - path.trim_start_matches('.').len();
        let segs: Vec<&str> = path[dots..].split('.').filter(|s| !s.is_empty()).collect();
        let at = |root: &str, least: usize| {
            (least..=segs.len()).rev().find_map(|n| {
                let base = join(root, &segs[..n].join("/"));
                let hit = [
                    join(&base, "__init__.py"),
                    format!("{base}.py"),
                    format!("{base}.pyi"),
                ];
                let files = self.first(hit);
                (!files.is_empty()).then(|| Target {
                    files,
                    rest: owned(&segs[n..]),
                })
            })
        };
        if dots > 0 {
            let mut dir = dir_of(from);
            for _ in 1..dots {
                dir = dir_of(dir);
            }
            return at(dir, 0);
        }
        // 절대 경로는 이 파일을 담은 폴더들과 그 `src`를 뿌리로 본다. 가까운 것부터다.
        let mut dir = Some(dir_of(from));
        while let Some(d) = dir {
            // 패키지 안의 폴더는 뿌리가 아니다. 안의 `logging.py`는 `import logging`이 아니다.
            let package = !self
                .first([join(d, "__init__.py"), join(d, "__init__.pyi")])
                .is_empty();
            if !package && let Some(t) = at(d, 1).or_else(|| at(&join(d, "src"), 1)) {
                return Some(t);
            }
            dir = (!d.is_empty()).then(|| dir_of(d));
        }
        None
    }

    fn rust(&self, from: &str, path: &str) -> Option<Target> {
        let segs: Vec<&str> = path.split("::").filter(|s| !s.is_empty()).collect();
        let (root, module) = self.rust_module(from);
        let supers = segs.iter().take_while(|s| **s == "super").count();
        let named = &segs[usize::from(matches!(*segs.first()?, "crate" | "self"))..];
        match *segs.first()? {
            "crate" => self.rust_path(&root, &[], named, from),
            "self" => self.rust_path(&root, &module, named, from),
            "super" => {
                let up = module.len().checked_sub(supers)?;
                self.rust_path(&root, &module[..up], &segs[supers..], from)
            }
            // 이 모듈의 하위 모듈이거나 저장소 안의 다른 크레이트다.
            first => {
                let mut child: Vec<&str> = module.clone();
                child.push(first);
                if self.rust_file(&root, &child).is_some() {
                    return self.rust_path(&root, &child, &segs[1..], from);
                }
                let file = self.crates.get(first)?;
                let lib = Root {
                    dir: dir_of(file).to_owned(),
                    file: file.clone(),
                };
                self.rust_path(&lib, &[], &segs[1..], from)
            }
        }
    }

    /// 파일이 든 크레이트의 뿌리와 그 안에서의 모듈 경로.
    fn rust_module<'a>(&'a self, from: &'a str) -> (Root, Vec<&'a str>) {
        self.rust_module_at(from, 0)
    }

    /// `#[path]`로 넣은 파일을 적는다. `file`은 저장소에서의 경로다.
    pub fn place(&mut self, from: &str, name: &str, file: String) {
        let by = (from.to_owned(), name.to_owned());
        self.placed_by.entry(file.clone()).or_insert(by);
        let own = self.placed.entry(from.to_owned()).or_default();
        own.entry(name.to_owned()).or_insert(file);
    }

    fn rust_module_at<'a>(&'a self, from: &'a str, depth: usize) -> (Root, Vec<&'a str>) {
        let root = |dir: &str, file: String| Root {
            dir: dir.to_owned(),
            file,
        };
        // `src/bin/x.rs`와 `tests/x.rs`는 저마다 크레이트다.
        let own = dir_of(from);
        if matches!(file_name(own), "bin" | "tests" | "benches" | "examples")
            && !self.files.contains(&join(own, "mod.rs"))
        {
            return (root(own, from.to_owned()), Vec::new());
        }
        let mut dir = own;
        let found = loop {
            let (lib, main) = (join(dir, "lib.rs"), join(dir, "main.rs"));
            match (self.files.contains(&lib), self.files.contains(&main)) {
                (true, true) => {
                    // 한 패키지에 둘 다 있으면 이 모듈을 선언한 쪽이다.
                    let first = from[dir.len()..]
                        .trim_start_matches('/')
                        .split(['/', '.'])
                        .next()
                        .unwrap_or("");
                    let has = |f: &str| self.mods.get(f).is_some_and(|m| m.contains(first));
                    let main_only = from == main || from != lib && has(&main) && !has(&lib);
                    break root(dir, if main_only { main } else { lib });
                }
                (true, false) => break root(dir, lib),
                (false, true) => break root(dir, main),
                _ => {}
            }
            if dir.is_empty() {
                // 폴더로는 어느 크레이트인지 모른다. `#[path]`로 넣은 것이면 넣은 쪽의 모듈이다.
                if let Some((up, name)) = self.placed_by.get(from).filter(|_| depth < 8) {
                    let (root, mut module) = self.rust_module_at(up, depth + 1);
                    module.push(name);
                    return (root, module);
                }
                return (root(own, from.to_owned()), Vec::new());
            }
            dir = dir_of(dir);
        };
        let inner = from[found.dir.len()..]
            .trim_start_matches('/')
            .trim_end_matches(".rs");
        let mut module: Vec<&str> = inner.split('/').collect();
        if from == found.file || matches!(module.last(), Some(&"mod")) {
            module.pop();
        }
        (found, module)
    }

    fn rust_file(&self, root: &Root, module: &[&str]) -> Option<String> {
        if module.is_empty() {
            return self.first([root.file.clone()]).pop();
        }
        let find = |base: &str| {
            self.first([format!("{base}.rs"), join(base, "mod.rs")])
                .pop()
        };
        if self.placed.is_empty() {
            return find(&join(&root.dir, &module.join("/")));
        }
        let (mut file, mut dir) = (Some(root.file.clone()), root.dir.clone());
        for name in module {
            let put = file.and_then(|f| self.placed.get(&f)?.get(*name));
            if let Some(to) = put {
                // `#[path]`로 넣은 파일의 하위 모듈은 그 파일과 같은 폴더에 있다.
                (file, dir) = (Some(to.clone()), dir_of(to).to_owned());
            } else {
                dir = join(&dir, name);
                file = find(&dir);
            }
        }
        file
    }

    fn rust_path(&self, root: &Root, base: &[&str], segs: &[&str], from: &str) -> Option<Target> {
        (0..=segs.len()).rev().find_map(|n| {
            let module = [base, &segs[..n]].concat();
            let file = self.rust_file(root, &module).or_else(|| {
                (n == 0 && self.rust_module(from).1 == base).then(|| from.to_owned())
            })?;
            Some(Target {
                files: vec![file],
                rest: owned(&segs[n..]),
            })
        })
    }

    /// 이 파일을 모듈로 담은 파일과 그 모듈의 이름.
    pub fn rust_parent(&self, file: &str) -> Option<(String, String)> {
        let (root, module) = self.rust_module(file);
        let (name, up) = module.split_last()?;
        Some((self.rust_file(&root, up)?, (*name).to_owned()))
    }

    /// 두 파일이 한 크레이트에 있는가.
    pub fn rust_same(&self, a: &str, b: &str) -> bool {
        self.rust_module(a).0 == self.rust_module(b).0
    }

    /// `child`가 `file` 모듈의 안쪽 모듈인가. 안쪽에서는 비공개로 들여온 것도 보인다.
    pub fn rust_within(&self, child: &str, file: &str) -> bool {
        let ((a, inner), (b, outer)) = (self.rust_module(child), self.rust_module(file));
        a == b && inner.starts_with(&outer)
    }
}

#[derive(PartialEq)]
struct Root {
    dir: String,
    file: String,
}

/// 저장소에 이름이 같은 파일이 있어도 `#include <…>`가 뜻하는 것은 C의 표준 헤더다.
const STANDARD: &[&str] = &[
    "assert.h",
    "complex.h",
    "ctype.h",
    "errno.h",
    "fenv.h",
    "float.h",
    "inttypes.h",
    "iso646.h",
    "limits.h",
    "locale.h",
    "math.h",
    "setjmp.h",
    "signal.h",
    "stdalign.h",
    "stdarg.h",
    "stdatomic.h",
    "stdbool.h",
    "stddef.h",
    "stdint.h",
    "stdio.h",
    "stdlib.h",
    "stdnoreturn.h",
    "string.h",
    "tgmath.h",
    "threads.h",
    "time.h",
    "uchar.h",
    "wchar.h",
    "wctype.h",
];

/// 폴더가 가장 가까운 것 하나. 거리가 같은 것이 여럿이면 `None`(spec/02 4.16절).
pub fn nearest<'a>(from: &str, all: impl Iterator<Item = &'a String>) -> Option<&'a String> {
    let mut best: Option<(usize, &String)> = None;
    let mut tied = false;
    for f in all {
        let d = distance(from, f);
        match best {
            Some((b, _)) if d > b => {}
            Some((b, _)) if d == b => tied = true,
            _ => {
                best = Some((d, f));
                tied = false;
            }
        }
    }
    best.filter(|_| !tied).map(|(_, f)| f)
}

/// 두 파일의 폴더 사이를 오가는 데 드는 걸음 수.
pub(in crate::graph) fn distance(a: &str, b: &str) -> usize {
    let split = |p| -> Vec<&str> { dir_of(p).split('/').filter(|s| !s.is_empty()).collect() };
    let (a, b) = (split(a), split(b));
    let shared = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    a.len() + b.len() - 2 * shared
}

pub fn lang_of(path: &str) -> Option<&'static Lang> {
    match source_of(path) {
        Some(Source::Parsed(l)) => Some(l),
        _ => None,
    }
}

fn owned(s: &[&str]) -> Vec<String> {
    s.iter().map(|s| (*s).to_owned()).collect()
}

pub(in crate::graph) fn file_name(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

fn dir_of(p: &str) -> &str {
    p.rsplit_once('/').map_or("", |(d, _)| d)
}

/// `.`과 `..`을 풀어 잇는다. 워크스페이스 밖으로 나가는 경로는 어느 파일과도 맞지 않게 `..`을 남긴다.
fn join(dir: &str, path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for s in dir.split('/').chain(path.split('/')) {
        match s {
            "" | "." => {}
            ".." if out.last().is_some_and(|l| *l != "..") => {
                out.pop();
            }
            _ => out.push(s),
        }
    }
    out.join("/")
}

/// 괄호가 닫힐 때까지.
fn enclosed(s: &str) -> &str {
    let (mut depth, mut quoted) = (1, false);
    for (i, c) in s.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '(' | '[' if !quoted => depth += 1,
            ')' | ']' if !quoted => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return &s[..i];
        }
    }
    s
}

fn toml_str<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let v = line.strip_prefix(key)?.trim_start().strip_prefix('=')?;
    v.trim().strip_prefix('"')?.split('"').next()
}

/// tsconfig의 주석과 끝 쉼표를 뺀다.
fn strip_jsonc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    let mut in_str = false;
    while let Some(c) = it.next() {
        match c {
            '\\' if in_str => {
                out.push(c);
                out.extend(it.next());
                continue;
            }
            '"' => in_str = !in_str,
            '/' if !in_str && it.peek() == Some(&'/') => {
                while it.next_if(|c| *c != '\n').is_some() {}
                continue;
            }
            '/' if !in_str && it.peek() == Some(&'*') => {
                it.next();
                let mut last = ' ';
                for c in it.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                continue;
            }
            '}' | ']' if !in_str => {
                let kept = out.trim_end();
                if kept.ends_with(',') {
                    out.truncate(kept.len() - 1);
                }
            }
            _ => {}
        }
        out.push(c);
    }
    out
}
