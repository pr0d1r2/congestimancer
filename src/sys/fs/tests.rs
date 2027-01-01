use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Command;

use rustix::fs::{StatVfs, StatVfsMountFlags};

use rustix::io::FdFlags;

use super::{
    FsStats, device_of, inherit_in, nice, set_nice, statvfs,
    try_lock_exclusive, try_lock_shared, unlock,
};

fn raw() -> StatVfs {
    StatVfs {
        f_bsize: 1_048_576,
        f_frsize: 4096,
        f_blocks: 1000,
        f_bfree: 300,
        f_bavail: 200,
        f_files: 50,
        f_ffree: 20,
        f_favail: 10,
        f_fsid: 7,
        f_flag: StatVfsMountFlags::empty(),
        f_namemax: 255,
    }
}

#[test]
fn counts_come_from_statvfs_in_fragments() {
    let stats = FsStats::from(raw());
    assert_eq!(
        stats,
        FsStats {
            fragment_size: 4096,
            blocks: 1000,
            blocks_free: 300,
            blocks_available: 200,
            files: 50,
            files_free: 20,
            files_available: 10,
        }
    );
    assert_eq!(stats.bytes_total(), 4_096_000);
    assert_eq!(stats.bytes_available(), 819_200);
}

#[test]
fn byte_totals_saturate() {
    let stats = FsStats::from(StatVfs {
        f_blocks: u64::MAX,
        f_bavail: u64::MAX,
        ..raw()
    });
    assert_eq!(stats.bytes_total(), u64::MAX);
    assert_eq!(stats.bytes_available(), u64::MAX);
}

#[test]
fn statvfs_of_a_missing_path_is_not_found() {
    let err = statvfs(Path::new("/nonexistent/cgmr/statvfs")).err();
    assert_eq!(err.map(|e| e.kind()), Some(io::ErrorKind::NotFound));
}

#[test]
fn statvfs_reads_the_fixture_tree_filesystem() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let stats = statvfs(dir).ok();
    assert!(stats.is_some_and(|s| s.fragment_size > 0));
}

/// A lock file of this test's own, removed by the guard.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let pid = std::process::id();
        Self(std::env::temp_dir().join(format!("cgmr-sys-{name}-{pid}")))
    }

    fn open(&self) -> io::Result<File> {
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&self.0)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn a_second_open_file_cannot_take_a_held_lock() -> io::Result<()> {
    let scratch = Scratch::new("flock");
    let first = scratch.open()?;
    let second = scratch.open()?;
    assert!(try_lock_exclusive(&first)?);
    assert!(!try_lock_exclusive(&second)?);
    unlock(&first)?;
    assert!(try_lock_exclusive(&second)?);
    unlock(&second)
}

#[test]
fn shared_locks_coexist_and_keep_an_exclusive_one_out() -> io::Result<()> {
    let scratch = Scratch::new("flock-shared");
    let first = scratch.open()?;
    let second = scratch.open()?;
    let third = scratch.open()?;
    assert!(try_lock_shared(&first)?);
    assert!(try_lock_shared(&second)?);
    assert!(!try_lock_exclusive(&third)?);
    unlock(&first)?;
    assert!(!try_lock_exclusive(&third)?);
    unlock(&second)?;
    assert!(try_lock_exclusive(&third)?);
    assert!(!try_lock_shared(&first)?);
    unlock(&third)
}

#[test]
fn setting_the_nice_value_it_has_is_allowed() -> io::Result<()> {
    let value = nice()?;
    set_nice(value)?;
    assert_eq!(nice()?, value);
    Ok(())
}

/// A shell that succeeds when it sees `file`'s descriptor open.
fn sees(file: &File) -> Command {
    let mut command = Command::new("/bin/sh");
    let test = format!("test -e /dev/fd/{}", file.as_raw_fd());
    command.args(["-c", &test]);
    command
}

#[test]
fn a_file_inherited_in_a_command_reaches_only_that_child() -> io::Result<()> {
    let scratch = Scratch::new("inherit-in");
    let file = scratch.open()?;
    let mut command = sees(&file);
    inherit_in(&mut command, &file);
    assert!(command.status()?.success(), "the command does not see it");
    assert!(!sees(&file).status()?.success(), "another child sees it");
    assert!(rustix::io::fcntl_getfd(&file)?.contains(FdFlags::CLOEXEC));
    Ok(())
}

#[test]
fn a_path_device_is_the_major_and_minor_of_its_st_dev() -> io::Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (major, minor) = device_of(dir)?;
    let st_dev = rustix::fs::stat(dir)?.st_dev;
    assert_eq!(rustix::fs::makedev(major, minor), st_dev);
    Ok(())
}

#[test]
fn a_symlink_reports_the_device_of_its_target() -> io::Result<()> {
    let scratch = Scratch::new("devlink");
    let target = Path::new(env!("CARGO_MANIFEST_DIR"));
    std::os::unix::fs::symlink(target, &scratch.0)?;
    assert_eq!(device_of(&scratch.0)?, device_of(target)?);
    Ok(())
}

#[test]
fn the_device_of_a_missing_path_is_not_found() {
    let err = device_of(Path::new("/nonexistent/cgmr/device")).err();
    assert_eq!(err.map(|e| e.kind()), Some(io::ErrorKind::NotFound));
}
