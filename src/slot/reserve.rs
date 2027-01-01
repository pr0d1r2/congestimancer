//! `--needs-mem X`: a reservation file per waiter, held by its `flock`
//! until the command exits; the ledger is the sum of the live ones
//! (src/slot:V7). The lock is shared, so another process may join the
//! reservation by name and keep it counted after the writer is gone
//! (src/slot:V14).

use std::fs::{self, File};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::file::{publish_shared, read_all, reap_if_dead, suffixes};
use super::{LockDir, SlotError};
use crate::sys::{try_lock_shared, unlock};
use crate::units::Bytes;

/// The name every reservation file starts with.
const PREFIX: &str = "+mem.";

/// Tells apart the reservations of this process.
static NEXT: AtomicU64 = AtomicU64::new(0);

/// A memory reservation: the file `+mem.<pid>.<n>` holding the byte
/// count, locked shared while this lives; the last holder to drop
/// removes it.
#[derive(Debug)]
pub struct Reservation {
    /// The open reservation file, locked.
    file: File,
    /// The reservation file.
    path: PathBuf,
    /// How much it reserves.
    bytes: Bytes,
}

impl Reservation {
    /// Reserves `bytes` in the ledger of `dir`.
    ///
    /// # Errors
    ///
    /// [`SlotError::Io`] when the reservation cannot be written.
    pub fn write(dir: &LockDir, bytes: Bytes) -> Result<Self, SlotError> {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("{PREFIX}{}.{n}", std::process::id());
        let file = publish_shared(dir.path(), &name, &bytes.0.to_string())
            .map_err(|e| SlotError::io(dir.path(), &e))?;
        let path = dir.path().join(name);
        Ok(Self { file, path, bytes })
    }

    /// Joins the live reservation `name` in `dir`, so this process holds
    /// it too: it stays counted until its last holder ends, the writer or
    /// this one (src/slot:V14).
    ///
    /// # Errors
    ///
    /// [`SlotError::Io`] when `name` names no reservation, or the
    /// reservation is missing or its holders are gone.
    pub fn join(dir: &LockDir, name: &str) -> Result<Self, SlotError> {
        let path = dir.path().join(name);
        let joined = if is_reservation(name) {
            join_at(&path)
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not the name of a memory reservation",
            ))
        };
        let (file, bytes) = joined.map_err(|e| SlotError::io(&path, &e))?;
        Ok(Self { file, path, bytes })
    }

    /// The reservation's file name in the lock dir, for a launcher to
    /// hand to a process that [`joins`](Self::join) it.
    #[must_use]
    pub fn name(&self) -> &str {
        self.path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
    }

    /// How much it reserves.
    #[must_use]
    pub const fn bytes(&self) -> Bytes {
        self.bytes
    }

    /// The locked reservation file, for a launcher that hands it to the
    /// command.
    #[must_use]
    pub const fn file(&self) -> &File {
        &self.file
    }
}

impl Drop for Reservation {
    /// Gives the lock back (every copy of the descriptor included,
    /// src/slot:B2) and removes the file only when no other holder is
    /// left (src/slot:V14).
    fn drop(&mut self) {
        let _ = unlock(&self.file);
        let _ = reap_if_dead(&self.path);
    }
}

/// Whether `name` is a reservation file name, `+mem.` and digits and
/// dots: never a path, so a join cannot leave the lock dir.
fn is_reservation(name: &str) -> bool {
    name.strip_prefix(PREFIX).is_some_and(|rest| {
        !rest.is_empty()
            && rest.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    })
}

/// The reservation at `path` locked shared and its byte count; an error
/// when it is missing, its holders are gone (the file is then removed)
/// or it does not parse.
fn join_at(path: &Path) -> io::Result<(File, Bytes)> {
    if reap_if_dead(path)? {
        return Err(gone());
    }
    let mut file = File::open(path)?;
    if !try_lock_shared(&file)? {
        return Err(gone());
    }
    let read = read_held(&mut file, path);
    if read.is_err() {
        unlock(&file)?;
    }
    read.map(|bytes| (file, bytes))
}

/// The error for a reservation with no live holder.
fn gone() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "no live reservation")
}

/// The byte count of the reservation `file` holds; [`gone`] when `path`
/// no longer names it (a reaper removed it between the probe and the
/// lock).
fn read_held(file: &mut File, path: &Path) -> io::Result<Bytes> {
    let named = match fs::metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(gone()),
        named => named?,
    };
    let held = file.metadata()?;
    if held.dev() != named.dev() || held.ino() != named.ino() {
        return Err(gone());
    }
    let text = read_all(file)?;
    let n = text.trim().parse().map_err(|_| {
        io::Error::new(io::ErrorKind::InvalidData, "an unreadable reservation")
    })?;
    Ok(Bytes(n))
}

/// The sum of every live reservation in `dir`; a reservation whose holder
/// died is removed, not counted (src/slot:V7).
///
/// # Errors
///
/// [`SlotError::Io`] when the lock dir cannot be read.
pub fn reserved_total(dir: &LockDir) -> Result<Bytes, SlotError> {
    let names = suffixes(dir.path(), PREFIX)
        .map_err(|e| SlotError::io(dir.path(), &e))?;
    let mut total: u64 = 0;
    for name in names {
        let path = dir.path().join(format!("{PREFIX}{name}"));
        let live = live_bytes(&path).map_err(|e| SlotError::io(&path, &e))?;
        total = total.saturating_add(live);
    }
    Ok(Bytes(total))
}

/// The bytes the reservation at `path` holds, or 0 when its holder is
/// gone (the file is then removed) or it does not parse.
fn live_bytes(path: &Path) -> io::Result<u64> {
    if reap_if_dead(path)? {
        return Ok(0);
    }
    match fs::read_to_string(path) {
        Ok(text) => Ok(text.trim().parse().unwrap_or(0)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests;
