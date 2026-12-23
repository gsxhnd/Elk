//! Move files to the platform trash instead of deleting them permanently.

use std::path::{Path, PathBuf};
/// Move a file or symbolic link into the user's trash. A failed move leaves
/// the source intact, including when the trash is on a different filesystem.
pub fn move_to_trash(path: &Path) -> std::io::Result<PathBuf> {
    move_into(path, &trash_dir()?)
}

fn move_into(path: &Path, trash_dir: &Path) -> std::io::Result<PathBuf> {
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.is_file() && !metadata.is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "only files or symbolic links can be moved to trash",
        ));
    }
    let name = path.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing file name")
    })?;
    std::fs::create_dir_all(trash_dir)?;
    // A private destination makes concurrent moves of files with the same name safe.
    let entry = tempfile::Builder::new()
        .prefix("Elk-")
        .tempdir_in(trash_dir)?;
    let dest = entry.path().join(name);
    std::fs::rename(path, &dest)?;
    let _ = entry.keep();
    Ok(dest)
}

fn trash_dir() -> std::io::Result<PathBuf> {
    let home = std::env::home_dir().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "home directory unavailable")
    })?;
    if cfg!(target_os = "macos") {
        Ok(home.join(".Trash"))
    } else if cfg!(target_os = "windows") {
        Ok(home.join("AppData").join("Local").join("ElkTrash"))
    } else {
        Ok(home
            .join(".local")
            .join("share")
            .join("Trash")
            .join("files"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_a_file_out_of_its_original_place() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("gone.txt");
        std::fs::write(&file, "keep me\n").unwrap();
        let dest = move_into(&file, &tmp.path().join("trash")).unwrap();
        assert!(!file.exists());
        assert_eq!(std::fs::read_to_string(dest).unwrap(), "keep me\n");
    }
}
