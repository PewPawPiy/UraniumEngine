use crate::vpk::VpkArchive;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct MountedFileSystem {
    archives: Vec<VpkArchive>,
    roots: Vec<PathBuf>,
}

impl MountedFileSystem {
    pub fn new(archives: Vec<VpkArchive>) -> Self {
        Self { archives, roots: Vec::new() }
    }

    pub fn add_root(&mut self, root: PathBuf) {
        let candidate = std::fs::canonicalize(&root).unwrap_or(root);
        if candidate.is_dir() && !self.roots.iter().any(|current| same_path(current, &candidate)) {
            self.roots.push(candidate);
        }
    }

    pub fn archive_count(&self) -> usize {
        self.archives.len()
    }

    pub fn file_count(&self) -> usize {
        self.archives.iter().map(VpkArchive::file_count).sum()
    }

    pub fn list_files_with_extension(&self, extension: &str) -> Vec<String> {
        let suffix = format!(".{}", extension.trim_start_matches('.').to_ascii_lowercase());
        let mut unique = BTreeSet::new();
        for archive in &self.archives {
            for path in archive.file_paths() {
                if path.to_ascii_lowercase().ends_with(&suffix) {
                    unique.insert(path.to_owned());
                }
            }
        }
        unique.into_iter().collect()
    }

    pub fn read_file(&self, virtual_path: &str) -> Result<Vec<u8>, String> {
        for archive in &self.archives {
            if archive.contains(virtual_path) {
                return archive.read_file(virtual_path);
            }
        }

        if let Some(relative) = safe_relative_path(virtual_path) {
            for root in &self.roots {
                let path = root.join(&relative);
                if path.is_file() {
                    return std::fs::read(&path).map_err(|error| format!("Не удалось прочитать {}: {error}", path.display()));
                }
            }
        }
        Err(format!("Файл не найден в подключённых VPK и папках игры: {virtual_path}"))
    }
}


fn safe_relative_path(value: &str) -> Option<PathBuf> {
    let normalized = value.replace('\\', "/");
    let mut result = PathBuf::new();
    for component in normalized.split('/') {
        if component.is_empty() || component == "." { continue; }
        if component == ".." || component.contains(':') { return None; }
        result.push(component);
    }
    (!result.as_os_str().is_empty()).then_some(result)
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = std::fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let right = std::fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    left == right
}
