//! 本地目录脚本来源：扫描脚本根目录并读取清单与源码，产出包快照。

use std::path::{Path, PathBuf};

use lingsense_core::script_source::{
    ScriptPackageSnapshot, ScriptPackageSource, ScriptPackageSourceError,
};

use crate::manifest::{MANIFEST_FILE, ScriptManifest};

/// 本地目录脚本来源；每个包含 `manifest.toml` 的目录是一个脚本包。
pub(crate) struct FsScriptSource {
    root: PathBuf,
}

impl FsScriptSource {
    /// 以脚本根目录构造。
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }
}

impl ScriptPackageSource for FsScriptSource {
    fn load_packages(&self) -> Result<Vec<ScriptPackageSnapshot>, ScriptPackageSourceError> {
        let packages = discover(&self.root)?;
        if packages.is_empty() {
            return Err(ScriptPackageSourceError::Unavailable {
                message: format!("no `{MANIFEST_FILE}` found under {}", self.root.display()),
            });
        }
        let mut snapshots = Vec::with_capacity(packages.len());
        for directory in packages {
            let manifest_path = directory.join(MANIFEST_FILE);
            let manifest = std::fs::read_to_string(&manifest_path).map_err(|error| {
                ScriptPackageSourceError::Manifest {
                    path: manifest_path.display().to_string(),
                    message: error.to_string(),
                }
            })?;
            let source = source_text(&directory, &manifest)?;
            snapshots.push(ScriptPackageSnapshot {
                label: directory.display().to_string(),
                expected_id: None,
                manifest,
                source,
            });
        }
        Ok(snapshots)
    }
}

/// 读取包内源码文本；清单非法时保留空源码，由运行时核心统一报告清单错误。
fn source_text(directory: &Path, manifest: &str) -> Result<String, ScriptPackageSourceError> {
    let Ok(parsed) = toml::from_str::<ScriptManifest>(manifest) else {
        return Ok(String::new());
    };
    if parsed.validate().is_err() {
        return Ok(String::new());
    }
    let source_path = directory.join(&parsed.file);
    std::fs::read_to_string(&source_path).map_err(|error| ScriptPackageSourceError::Io {
        script: parsed.id,
        path: source_path.display().to_string(),
        message: error.to_string(),
    })
}

/// 递归发现包含清单的脚本包目录；不进入已识别包的子目录。
fn discover(root: &Path) -> Result<Vec<PathBuf>, ScriptPackageSourceError> {
    if !root.is_dir() {
        return Err(ScriptPackageSourceError::Unavailable {
            message: format!("script root {} is not a directory", root.display()),
        });
    }
    let mut packages = Vec::new();
    walk(root, 0, &mut packages).map_err(|error| ScriptPackageSourceError::Unavailable {
        message: format!("failed to scan {}: {error}", root.display()),
    })?;
    packages.sort();
    Ok(packages)
}

fn walk(directory: &Path, depth: usize, packages: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if depth > 3 {
        return Ok(());
    }
    if directory.join(MANIFEST_FILE).is_file() {
        packages.push(directory.to_path_buf());
        return Ok(());
    }
    let mut entries: Vec<_> = std::fs::read_dir(directory)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let file_type = entry.file_type()?;
        if !file_type.is_dir() || file_type.is_symlink() {
            continue;
        }
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        walk(&entry.path(), depth + 1, packages)?;
    }
    Ok(())
}
