//! Cache directory footprint helpers for reports.

use eyre::{Context, Result};
use std::path::Path;

/// Logical bytes of every regular file under `root`.
///
/// Missing directories count as zero. Directories, symlinks, and filesystem
/// block sizes are not counted. Errors other than a missing root are returned
/// so a report never silently understates the cache.
pub(crate) fn directory_bytes(root: &Path) -> Result<u64> {
    let mut total = 0_u64;
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let listing = match std::fs::read_dir(&directory) {
            Ok(listing) => listing,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error)
                    .wrap_err_with(|| format!("failed to read {}", directory.display()));
            }
        };
        for entry in listing {
            let entry = entry?;
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            if metadata.is_dir() {
                pending.push(entry.path());
            } else if metadata.is_file() {
                total = total.saturating_add(metadata.len());
            }
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_bytes_sums_regular_files_only() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("nested")).unwrap();
        std::fs::write(root.path().join("one"), b"1234").unwrap();
        std::fs::write(root.path().join("nested/two"), b"abcdef").unwrap();

        assert_eq!(directory_bytes(root.path()).unwrap(), 10);
        assert_eq!(directory_bytes(&root.path().join("missing")).unwrap(), 0);
    }
}
