use std::fs;
use std::io;

use super::{Reservation, reserved_total};
use crate::slot::LockDir;
use crate::slot::scratch::{Scratch, eventually};
use crate::sys::try_lock_shared;
use crate::units::Bytes;

fn reserve(dir: &LockDir, n: u64) -> io::Result<Reservation> {
    Reservation::write(dir, Bytes(n)).map_err(io::Error::other)
}

fn join(dir: &LockDir, name: &str) -> io::Result<Reservation> {
    Reservation::join(dir, name).map_err(io::Error::other)
}

fn total(dir: &LockDir) -> io::Result<u64> {
    reserved_total(dir).map(|b| b.0).map_err(io::Error::other)
}

#[test]
fn an_empty_ledger_reserves_nothing() -> io::Result<()> {
    let scratch = Scratch::new("reserve-empty")?;
    assert_eq!(total(&scratch.lock_dir()?)?, 0);
    Ok(())
}

#[test]
fn live_reservations_add_up_and_go_on_drop() -> io::Result<()> {
    let scratch = Scratch::new("reserve-sum")?;
    let dir = scratch.lock_dir()?;
    let one = reserve(&dir, 1_000)?;
    let two = reserve(&dir, 2_000)?;
    assert_eq!(one.bytes(), Bytes(1_000));
    assert_eq!(total(&dir)?, 3_000);
    drop(one);
    assert_eq!(eventually(|| total(&dir), |t| *t == 2_000)?, 2_000);
    drop(two);
    assert_eq!(eventually(|| total(&dir), |t| *t == 0)?, 0);
    assert_eq!(fs::read_dir(scratch.path())?.count(), 0);
    Ok(())
}

#[test]
fn a_dead_reservation_is_removed_not_counted() -> io::Result<()> {
    let scratch = Scratch::new("reserve-dead")?;
    let dir = scratch.lock_dir()?;
    let dead = scratch.path().join("+mem.1.0");
    fs::write(&dead, "5000")?;
    let _live = reserve(&dir, 7)?;
    assert_eq!(total(&dir)?, 7);
    assert!(!dead.exists());
    Ok(())
}

#[test]
fn the_sum_saturates() -> io::Result<()> {
    let scratch = Scratch::new("reserve-max")?;
    let dir = scratch.lock_dir()?;
    let _a = reserve(&dir, u64::MAX)?;
    let _b = reserve(&dir, 1)?;
    assert_eq!(total(&dir)?, u64::MAX);
    Ok(())
}

#[test]
fn a_reservation_is_named_in_the_ledger() -> io::Result<()> {
    let scratch = Scratch::new("reserve-name")?;
    let dir = scratch.lock_dir()?;
    let held = reserve(&dir, 1)?;
    let pid = std::process::id();
    assert!(held.name().starts_with(&format!("+mem.{pid}.")));
    assert!(scratch.path().join(held.name()).exists());
    Ok(())
}

#[test]
fn a_joined_reservation_outlives_its_writer() -> io::Result<()> {
    let scratch = Scratch::new("reserve-join")?;
    let dir = scratch.lock_dir()?;
    let writer = reserve(&dir, 4_000)?;
    let joined = join(&dir, writer.name())?;
    assert_eq!(joined.bytes(), Bytes(4_000));
    assert_eq!(total(&dir)?, 4_000);
    drop(writer);
    assert_eq!(total(&dir)?, 4_000);
    assert_eq!(total(&dir)?, 4_000);
    drop(joined);
    assert_eq!(eventually(|| total(&dir), |t| *t == 0)?, 0);
    assert_eq!(fs::read_dir(scratch.path())?.count(), 0);
    Ok(())
}

#[test]
fn the_writer_still_holds_after_a_joiner_goes() -> io::Result<()> {
    let scratch = Scratch::new("reserve-join-first")?;
    let dir = scratch.lock_dir()?;
    let writer = reserve(&dir, 9)?;
    drop(join(&dir, writer.name())?);
    assert_eq!(total(&dir)?, 9);
    drop(writer);
    assert_eq!(eventually(|| total(&dir), |t| *t == 0)?, 0);
    Ok(())
}

#[test]
fn a_dead_or_missing_reservation_cannot_be_joined() -> io::Result<()> {
    let scratch = Scratch::new("reserve-join-dead")?;
    let dir = scratch.lock_dir()?;
    fs::write(scratch.path().join("+mem.1.0"), "5000")?;
    assert!(join(&dir, "+mem.1.0").is_err());
    assert!(!scratch.path().join("+mem.1.0").exists());
    assert!(join(&dir, "+mem.1.1").is_err());
    assert_eq!(total(&dir)?, 0);
    Ok(())
}

#[test]
fn only_a_reservation_name_can_be_joined() -> io::Result<()> {
    let scratch = Scratch::new("reserve-join-name")?;
    let dir = scratch.lock_dir()?;
    let writer = reserve(&dir, 1)?;
    let inside = format!("x/../{}", writer.name());
    for name in ["", "+mem.", "+slot.k.0", "../+mem.1.0", inside.as_str()] {
        assert!(join(&dir, name).is_err(), "{name:?} was joined");
    }
    Ok(())
}

#[test]
fn an_unreadable_reservation_cannot_be_joined() -> io::Result<()> {
    let scratch = Scratch::new("reserve-join-junk")?;
    let dir = scratch.lock_dir()?;
    let path = scratch.path().join("+mem.1.0");
    fs::write(&path, "junk")?;
    let holder = fs::File::open(&path)?;
    assert!(try_lock_shared(&holder)?);
    assert!(join(&dir, "+mem.1.0").is_err());
    assert!(path.exists());
    assert_eq!(total(&dir)?, 0);
    Ok(())
}
