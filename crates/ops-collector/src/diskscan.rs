//! Which folders take the disk. Walks the read-only mounts of the host that the collector is given (`SCAN_PATHS`) and
//! keeps the biggest folders. It only reads sizes, never file contents. Runs every ten minutes in the background.

use ops_types::{DiskScan, FolderSize};
use std::{fs, os::unix::fs::MetadataExt, path::Path};

const MAX_DEPTH: usize = 5;
const MAX_FILES: u64 = 2_000_000;
const KEEP: usize = 12;

struct Walk {
    files: u64,
    unreadable: u64,
    partial: bool,
    folders: Vec<FolderSize>,
}

/// Space on disk (blocks, not the length of the content) of everything below `path`. Folders down to `MAX_DEPTH` are noted.
fn walk(path: &Path, label: &str, depth: usize, state: &mut Walk) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        state.unreadable += 1;
        return 0;
    };
    let mut total = 0;
    for entry in entries.flatten() {
        if state.files >= MAX_FILES {
            state.partial = true;
            break;
        }
        // Symlinks are not followed: they would count a folder twice or leave the mount.
        let Ok(meta) = fs::symlink_metadata(entry.path()) else { continue };
        if meta.file_type().is_symlink() {
            continue;
        }
        state.files += 1;
        if meta.is_dir() {
            let name = format!("{label}/{}", entry.file_name().to_string_lossy());
            total += walk(&entry.path(), &name, depth + 1, state);
        } else {
            total += meta.blocks() * 512;
        }
    }
    if depth <= MAX_DEPTH && depth > 0 {
        state.folders.push(FolderSize { path: label.to_string(), bytes: total });
    }
    total
}

/// `roots` are (label shown in the app, path inside this container).
pub fn scan(roots: &[(String, String)], at: u64) -> DiskScan {
    let mut state = Walk { files: 0, unreadable: 0, partial: false, folders: Vec::new() };
    for (label, path) in roots {
        let total = walk(Path::new(path), label, 1, &mut state);
        // The root itself, so a mount that is one big folder still shows up.
        state.folders.push(FolderSize { path: label.clone(), bytes: total });
    }
    // A folder contains its children, so listing both would repeat the same space. Keep a folder only when its
    // children do not already explain most of it, or when it is a leaf.
    let all = state.folders.clone();
    let mut folders: Vec<FolderSize> = all
        .iter()
        .filter(|f| {
            let children: u64 = all.iter().filter(|c| c.path.starts_with(&format!("{}/", f.path)) && c.path[f.path.len() + 1..].find('/').is_none()).map(|c| c.bytes).sum();
            f.bytes == 0 || children * 10 < f.bytes * 6
        })
        .cloned()
        .collect();
    folders.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    folders.truncate(KEEP);
    DiskScan { generated_at: at, folders, unreadable: state.unreadable, partial: state.partial }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_big_folder_and_not_its_parents() {
        let base = std::env::temp_dir().join(format!("ops-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("src/target/debug")).unwrap();
        fs::create_dir_all(base.join("src/code")).unwrap();
        fs::write(base.join("src/target/debug/big.bin"), vec![1u8; 4 * 1024 * 1024]).unwrap();
        fs::write(base.join("src/code/small.txt"), "x").unwrap();
        let result = scan(&[("/opt".into(), base.to_string_lossy().into())], 1);
        let first = &result.folders[0];
        assert_eq!(first.path, "/opt/src/target/debug");
        assert!(first.bytes >= 4 * 1024 * 1024);
        assert!(!result.folders.iter().any(|f| f.path == "/opt/src/target"), "the parent only repeats its child");
        fs::remove_dir_all(&base).unwrap();
    }
}
