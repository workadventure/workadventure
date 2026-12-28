//! Roll back a failed disk publication while the storage write lock is held.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::{fs, io};

pub(super) const BACKUP_PREFIX: &str = ".wa-upload-backup-";

enum Undo {
    Restore { original: PathBuf, backup: PathBuf },
    RemoveFile(PathBuf),
    RemoveDir(PathBuf),
}

impl Undo {
    fn apply(self) -> io::Result<()> {
        match self {
            Self::Restore { original, backup } => fs::rename(backup, original),
            Self::RemoveFile(path) => fs::remove_file(path),
            Self::RemoveDir(path) => fs::remove_dir(path),
        }
    }
}

fn make_parents(path: &Path, undo: &mut Vec<Undo>) -> io::Result<()> {
    let mut missing = Vec::new();
    for parent in path.ancestors().skip(1) {
        if parent.try_exists()? {
            break;
        }
        missing.push(parent);
    }
    for parent in missing.into_iter().rev() {
        fs::create_dir(parent)?;
        undo.push(Undo::RemoveDir(parent.into()));
    }
    Ok(())
}

fn move_aside(original: PathBuf, backup: PathBuf, undo: &mut Vec<Undo>) -> io::Result<()> {
    fs::create_dir_all(backup.parent().expect("path below backup directory"))?;
    if backup.try_exists()? {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(&original, &backup)?;
    undo.push(Undo::Restore { original, backup });
    Ok(())
}

// Keep the old file readable until the atomic rename. Some volumes lack hard links.
fn save_original(original: &Path, saved: &Path) -> io::Result<()> {
    fs::create_dir_all(saved.parent().expect("path below backup directory"))?;
    if fs::hard_link(original, saved).is_err() {
        let mut source = fs::File::open(original)?;
        let mut copy = fs::File::create_new(saved)?;
        io::copy(&mut source, &mut copy)?;
        copy.set_permissions(source.metadata()?.permissions())?;
    }
    Ok(())
}

fn replace(
    dir: &Path,
    staged: &Path,
    backup: &Path,
    names: &[String],
    deletes: &[String],
    undo: &mut Vec<Undo>,
) -> io::Result<()> {
    let targets: HashSet<_> = names.iter().map(String::as_str).collect();
    for name in deletes {
        // A directory becoming a file moves as one unit, including its old contents.
        if !name.match_indices('/').any(|(i, _)| targets.contains(&name[..i])) {
            move_aside(dir.join(name), backup.join(name), undo)?;
        }
    }
    for name in names {
        let target = dir.join(name);
        let saved = backup.join(name);
        make_parents(&target, undo)?;
        let reverse = match fs::symlink_metadata(&target) {
            Ok(meta) if meta.is_file() => {
                save_original(&target, &saved)?;
                Undo::Restore { original: target.clone(), backup: saved }
            }
            Ok(meta) if meta.is_dir() => {
                move_aside(target.clone(), saved, undo)?;
                Undo::RemoveFile(target.clone())
            }
            Ok(_) => return Err(io::Error::other("Unsupported entry in upload directory")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Undo::RemoveFile(target.clone()),
            Err(e) => return Err(e),
        };
        fs::rename(staged.join(name), target)?;
        undo.push(reverse);
    }
    Ok(())
}

pub(super) fn publish_files(
    dir: &Path,
    staged: &Path,
    names: Vec<String>,
    deletes: Vec<String>,
    changed: &mut HashSet<String>,
) -> io::Result<()> {
    let backup = tempfile::Builder::new().prefix(BACKUP_PREFIX).tempdir_in(dir)?;
    let mut undo = Vec::new();
    let result = replace(dir, staged, backup.path(), &names, &deletes, &mut undo);
    if result.is_err() && rollback(undo, backup) {
        return result;
    }
    // On incomplete recovery, invalidate every potentially affected WAM.
    changed.extend(names.into_iter().chain(deletes).filter(|name| name.ends_with(".wam")));
    result
}

fn rollback(undo: Vec<Undo>, backup: tempfile::TempDir) -> bool {
    let mut restored = true;
    for action in undo.into_iter().rev() {
        if let Err(error) = action.apply() {
            restored = false;
            tracing::error!(%error, "failed to undo a map upload operation");
        }
    }
    if !restored {
        let path = backup.keep();
        tracing::error!(backup = %path.display(), "map upload needs recovery");
    }
    restored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_collisions_never_overwrite_the_first_copy() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("scene.wam");
        let saved = root.path().join("backup/scene.wam");
        fs::write(&original, b"edits").unwrap();
        save_original(&original, &saved).unwrap();
        fs::remove_file(&original).unwrap();
        fs::write(&original, b"new").unwrap();
        assert_eq!(save_original(&original, &saved).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert!(move_aside(original.clone(), saved.clone(), &mut vec![]).is_err());
        assert_eq!(fs::read(saved).unwrap(), b"edits");
        assert_eq!(fs::read(original).unwrap(), b"new");
    }

    #[test]
    fn rollback_keeps_unrestored_files_and_continues_after_an_error() {
        let root = tempfile::tempdir().unwrap();
        let backup = tempfile::Builder::new().prefix(BACKUP_PREFIX).tempdir_in(root.path()).unwrap();
        let saved = backup.path().join("blocked.wam");
        let restored = root.path().join("restored.wam");
        let blocked = root.path().join("blocked.wam");
        fs::create_dir(&blocked).unwrap();
        fs::write(&saved, b"blocked").unwrap();
        fs::write(backup.path().join("restored.wam"), b"edits").unwrap();
        let undo = vec![
            Undo::Restore { original: restored.clone(), backup: backup.path().join("restored.wam") },
            Undo::Restore { original: blocked, backup: saved.clone() },
        ];
        assert!(!rollback(undo, backup));
        assert_eq!(fs::read(saved).unwrap(), b"blocked");
        assert_eq!(fs::read(restored).unwrap(), b"edits");
    }
}
