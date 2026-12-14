use ops_types::Disk;

/// Space on the filesystem that holds `path`. A bind mount from the host reports the host's disk.
pub fn usage(path: &str) -> Option<Disk> {
    let stat = rustix::fs::statvfs(path).ok()?;
    let block = if stat.f_frsize > 0 { stat.f_frsize } else { stat.f_bsize };
    let total = stat.f_blocks.saturating_mul(block);
    let free = stat.f_bavail.saturating_mul(block);
    if total == 0 {
        return None;
    }
    Some(Disk { total_bytes: total, free_bytes: free, used_percent: ((total - free) as f64 / total as f64 * 1000.0).round() / 10.0, days_until_full: None })
}

#[cfg(test)]
mod tests {
    #[test]
    fn reports_the_root_filesystem() {
        let disk = super::usage("/").expect("statvfs on /");
        assert!(disk.total_bytes > 0 && disk.free_bytes <= disk.total_bytes);
        assert!((0.0..=100.0).contains(&disk.used_percent));
    }

    #[test]
    fn a_missing_path_is_none() {
        assert!(super::usage("/definitely/not/here").is_none());
    }
}
