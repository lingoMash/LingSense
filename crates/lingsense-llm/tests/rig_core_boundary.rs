//! LLM 协议库的依赖边界检查（模块允许清单式，见 ADR 0006）。
//!
//! 约定：
//! 1. 只有 `lingsense-llm` 可以依赖 `rig-core`，其他 crate 的 `Cargo.toml` 与源码均不得出现；
//! 2. `lingsense-llm` 内只有列出的适配模块可以引用 `rig_core`，新增模块默认没有权限；
//! 3. 适配模块之外的源码（含公共接口与集成测试）不得引用 rig，rig 类型不外泄。
//!
//! 检查基于逐行扫描并忽略行注释；边界测试自身不在扫描范围内。

use std::fs;
use std::path::{Path, PathBuf};

/// 唯一允许直接依赖该协议库的 crate。
const LLM_CRATE: &str = "lingsense-llm";

/// 依赖在 `Cargo.toml` 中的写法。
const DEPENDENCY_NAME: &str = "rig-core";

/// 依赖在 Rust 源码中的写法。
const CRATE_PATH: &str = "rig_core";

/// `lingsense-llm` 内允许引用 rig 的适配模块（相对 `src/` 的路径）。
const ALLOWED_ADAPTER_MODULES: &[&str] = &[
    "error.rs",     // 错误映射
    "provider.rs",  // 供应商清单适配
    "openai.rs",    // OpenAI 兼容对话适配
    "anthropic.rs", // Anthropic Messages 对话适配
    "gemini.rs",    // Gemini GenerateContent 对话适配
    "stream.rs",    // 协议流归一化与观测
];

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

/// 一行代码是否以标识符形式引用了 rig。
fn references_rig(code: &str) -> bool {
    code.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .any(|token| token == CRATE_PATH)
}

#[test]
fn rig_core_is_confined_to_llm_adapters() {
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
            // 边界测试自身需要引用 rig 证明允许模块可达，不计入扫描。
            if file
                .file_name()
                .is_some_and(|name| name == "rig_core_boundary.rs")
            {
                continue;
            }
            scanned += 1;
            let relative_to_src = file
                .strip_prefix(crate_dir.join("src"))
                .ok()
                .map(|path| path.to_string_lossy().replace('\\', "/"));
            let allowed = is_llm
                && relative_to_src
                    .as_deref()
                    .is_some_and(|rel| ALLOWED_ADAPTER_MODULES.contains(&rel));
            if allowed {
                continue;
            }
            let text = fs::read_to_string(&file)
                .unwrap_or_else(|err| panic!("读取 {} 失败: {err}", file.display()));
            for (index, raw) in text.lines().enumerate() {
                let code = code_part(raw);
                if code.contains(CRATE_PATH) && references_rig(code) {
                    let location = format!("{}:{}", file.display(), index + 1);
                    violations.push(if is_llm {
                        format!("{location} 位于允许清单之外的模块，不得引用 {CRATE_PATH}")
                    } else {
                        format!("{location} 在 {crate_name} 中引用了 {CRATE_PATH}")
                    });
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
