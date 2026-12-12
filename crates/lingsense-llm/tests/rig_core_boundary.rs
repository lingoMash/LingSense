//! LLM 协议库的依赖边界检查。
//!
//! PLAN §2.2 规定：只有 `lingsense-llm` 可以直接引用该协议库，且只允许
//! completion、streaming、providers、tool、telemetry 五个模块。本测试把这条纪律
//! 变成门禁：
//!
//! 1. 其他 crate 的 `Cargo.toml` 不得声明该依赖；
//! 2. 其他 crate 的源码不得出现该库的代码引用；
//! 3. 本 crate 源码不得引用被禁模块。
//!
//! 检查基于逐行扫描并忽略行注释；块注释与字符串中的同名字样不参与判定。

use std::fs;
use std::path::{Path, PathBuf};

/// 唯一允许直接依赖该协议库的 crate。
const LLM_CRATE: &str = "lingsense-llm";

/// `lingsense-llm` 内禁止引用的模块。
const FORBIDDEN_MODULES: &[&str] = &["catalog", "conversation", "effect", "loaders", "serve"];

/// 依赖在 `Cargo.toml` 中的写法。
const DEPENDENCY_NAME: &str = "rig-core";

/// 依赖在 Rust 源码中的写法。
const CRATE_PATH: &str = "rig_core";

/// 定位 workspace 的 `crates/` 目录。
fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("lingsense-llm 应位于 crates/ 目录下")
        .to_path_buf()
}

/// 递归收集 `dir` 下的 Rust 源文件。
fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// 截掉行注释，只保留代码部分。
fn code_part(line: &str) -> &str {
    line.split("//").next().unwrap_or_default()
}

/// 判断一行代码是否引用了指定模块。
fn references_module(code: &str, module: &str) -> bool {
    if code.contains(&format!("{CRATE_PATH}::{module}")) {
        return true;
    }
    let Some((_, tail)) = code.split_once(&format!("{CRATE_PATH}::{{")) else {
        return false;
    };
    let group = tail.split(['}', '{']).next().unwrap_or_default();
    group
        .split(',')
        .any(|item| item.trim().split("::").next() == Some(module))
}

/// 列出一行代码引用的被禁模块。
fn forbidden_modules_in(code: &str) -> Vec<&'static str> {
    FORBIDDEN_MODULES
        .iter()
        .copied()
        .filter(|module| references_module(code, module))
        .collect()
}

#[test]
fn rig_core_is_confined_to_llm_crate() {
    let crates = crates_dir();
    let entries =
        fs::read_dir(&crates).unwrap_or_else(|err| panic!("读取 {} 失败: {err}", crates.display()));

    let mut violations = Vec::new();
    let mut scanned = 0usize;

    for entry in entries.flatten() {
        let crate_dir = entry.path();
        if !crate_dir.is_dir() {
            continue;
        }
        let crate_name = crate_dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let is_llm = crate_name == LLM_CRATE;

        let manifest = crate_dir.join("Cargo.toml");
        let manifest_text = fs::read_to_string(&manifest)
            .unwrap_or_else(|err| panic!("读取 {} 失败: {err}", manifest.display()));
        if !is_llm && manifest_text.contains(DEPENDENCY_NAME) {
            violations.push(format!(
                "{crate_name}/Cargo.toml 声明了 {DEPENDENCY_NAME} 依赖"
            ));
        }

        let mut files = Vec::new();
        collect_rust_files(&crate_dir.join("src"), &mut files);
        collect_rust_files(&crate_dir.join("tests"), &mut files);

        for file in files {
            scanned += 1;
            let text = fs::read_to_string(&file)
                .unwrap_or_else(|err| panic!("读取 {} 失败: {err}", file.display()));
            for (index, raw) in text.lines().enumerate() {
                let code = code_part(raw);
                if !code.contains(CRATE_PATH) {
                    continue;
                }
                let location = format!("{}:{}", file.display(), index + 1);
                if is_llm {
                    for module in forbidden_modules_in(code) {
                        violations.push(format!("{location} 引用了被禁模块 {module}"));
                    }
                } else {
                    violations.push(format!("{location} 在 {crate_name} 中引用了 {CRATE_PATH}"));
                }
            }
        }
    }

    assert!(scanned > 0, "未扫描到任何 Rust 源文件，边界检查未生效");
    assert!(
        violations.is_empty(),
        "依赖边界被破坏：\n{}",
        violations.join("\n")
    );
}

/// 允许清单中的模块必须真实可用，同时证明本 crate 的依赖声明有效。
#[test]
fn allowed_protocol_modules_are_reachable() {
    let _: Option<rig_core::completion::ToolDefinition> = None;
}
