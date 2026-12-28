//! Where the programs are, and how one is replaced so that a cut in between leaves the old or the new one.
//!
//! | Folder | Holds |
//! |---|---|
//! | `<Product>` | the program |
//! | `_incoming` | the untouched files of a release; only administrators may look in |
//! | `_new/<Product>` | unpacked and checked |
//! | `_old/<Product>` | the version before, while it is replaced |
//! | `_trash` | what is to be deleted. Nothing is ever taken back from here |
//! | `_state/<Product>.fastsig` | the signed list of the highest version that was installed, also after removal |
//! | `_lock` | held while something is changed; only administrators may look in |
//!
//! The folder of a running program must not be moved. FastSetup itself is running while it is replaced, and Windows
//! does allow moving its file, so there the one file is moved and the folder stays. Until that is done the version
//! before is `FastSetup/FastSetup.old.exe`, so there is always one that can be started to put things right.
use std::{
    cmp::Ordering,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use crate::{Key, Product, Refusal, Release, Version, MOST_RELEASE_BYTES};

/// The points at which the tests cut an installation off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Unpacked,
    StateWritten,
    OldMovedAway,
    NewInPlace,
}

/// What lies in the folder of a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    No,
    /// This version: the note says so, the program file is the one on its list, and every other listed file is
    /// there with its size.
    Version(Version),
    /// Something is there, but not what the note says. A run was cut off between the note and the change, or
    /// something was changed by hand.
    Unclear,
}

/// The folder that holds all programs.
pub struct Place {
    root: PathBuf,
}

impl Place {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// To be made by the caller with its special rights, and only when it does not exist.
    pub fn incoming(&self) -> PathBuf {
        self.root.join("_incoming")
    }

    pub fn incoming_release(&self) -> PathBuf {
        self.incoming().join("release.fastsig")
    }

    pub fn incoming_archive(&self) -> PathBuf {
        self.incoming().join("archive.zip")
    }

    pub fn program(&self, product: Product) -> PathBuf {
        self.root.join(product.name())
    }

    /// Whether `file` of a program is really gone. False also when that cannot be told: only "not found" counts.
    ///
    /// While a program is replaced, its folder is away for a moment and the version before lies in `_old`, so both
    /// places are looked at. The first is looked at again at the end, because a replacement that ended between the two
    /// looks has moved the new version in and the old one out, which only that sees.
    pub fn is_gone(&self, product: Product, file: &str) -> bool {
        let is_missing = |path: &Path| matches!(exists(path), Ok(false));
        let program = self.program(product).join(file);
        is_missing(&program) && is_missing(&self.old(product)) && is_missing(&program)
    }

    /// Puts right what an interrupted run has left. To be called before anything else; when it fails, stop.
    pub fn recover(&self) -> Result<(), Refusal> {
        for product in Product::ALL {
            let (current, old) = (self.current(product), self.old(product));
            if !exists(&old)? {
                continue;
            }
            if exists(&current)? {
                self.trash(&old).map_err(|error| in_use(product, error))?;
            } else {
                move_to(&old, &current).map_err(|error| in_use(product, error))?;
            }
        }
        for leftover in ["_new", "_incoming"] {
            let path = self.root.join(leftover);
            if exists(&path)? {
                self.trash(&path)?;
            }
        }
        self.empty_trash();
        Ok(())
    }

    /// Installs what lies in `_incoming`.
    pub fn install(&self, product: Product, keys: &[Key]) -> Result<(), Refusal> {
        self.install_until(product, keys, |_| true)
    }

    /// `goes_on` is false to stop after a step, as if the power had failed.
    #[doc(hidden)]
    pub fn install_until(&self, product: Product, keys: &[Key], goes_on: impl Fn(Step) -> bool) -> Result<(), Refusal> {
        let release = Release::read(read_small(&self.incoming_release())?, keys)?;
        if release.product != product {
            return Err(Refusal::OtherProduct);
        }
        self.check_version(&release)?;
        // Before the long work, and once more right before the change.
        check_not_running(product, &self.current(product))?;
        let unpacked = self.root.join("_new").join(product.name());
        release.unpack(&mut File::open(self.incoming_archive())?, &unpacked)?;
        if !goes_on(Step::Unpacked) {
            return Ok(());
        }
        check_not_running(product, &self.current(product))?;
        // Noted before the change: after a cut the same version may be installed again, but no older one.
        self.write_state(&release)?;
        if !goes_on(Step::StateWritten) {
            return Ok(());
        }

        let (current, old) = (self.current(product), self.old(product));
        let new = match product {
            Product::FastSetup => unpacked.join("FastSetup.exe"),
            _ => unpacked,
        };
        fs::create_dir_all(parent(&old))?;
        fs::create_dir_all(parent(&current))?;
        let had_old = exists(&current)?;
        if had_old {
            move_to(&current, &old).map_err(|error| in_use(product, error))?;
        }
        if !goes_on(Step::OldMovedAway) {
            return Ok(());
        }
        if let Err(error) = move_to(&new, &current) {
            if had_old {
                move_to(&old, &current)?;
            }
            return Err(error.into());
        }
        if !goes_on(Step::NewInPlace) {
            return Ok(());
        }
        // The new version is in place, so what cannot be tidied up now waits for the next run.
        let _ = self.recover();
        Ok(())
    }

    /// Removes the program only. The note about its version stays, so that an older one is still refused later.
    pub fn remove(&self, product: Product) -> Result<(), Refusal> {
        if product == Product::FastSetup {
            return Err(Refusal::IsFastSetup);
        }
        let current = self.current(product);
        if !exists(&current)? {
            return Err(Refusal::NotInstalled(product));
        }
        check_not_running(product, &current)?;
        self.trash(&current).map_err(|error| in_use(product, error))?;
        self.empty_trash();
        Ok(())
    }

    /// What is there now, compared with the note. Only for showing.
    pub fn installed(&self, product: Product) -> Result<Installed, Refusal> {
        if !exists(&self.current(product))? {
            return Ok(if exists(&self.old(product))? { Installed::Unclear } else { Installed::No });
        }
        let Some(noted) = self.noted(product)? else { return Ok(Installed::Unclear) };
        let is_noted = noted.is_in(&self.program(product))?;
        Ok(if is_noted { Installed::Version(noted.version) } else { Installed::Unclear })
    }

    /// Whether this version may be installed over what was there. Used for the list before raising, too.
    pub fn check_version(&self, release: &Release) -> Result<(), Refusal> {
        let Some(installed) = self.noted(release.product)? else { return Ok(()) };
        match release.version.cmp(&installed.version) {
            Ordering::Greater => Ok(()),
            Ordering::Equal if release.is_same_list(&installed) => Ok(()),
            Ordering::Equal => Err(Refusal::SameVersionDiffers),
            Ordering::Less => Err(Refusal::Older { installed: installed.version, offered: release.version }),
        }
    }

    /// The note about the highest version that was installed, if there is one.
    fn noted(&self, product: Product) -> Result<Option<Release>, Refusal> {
        let path = self.state(product);
        if !exists(&path)? {
            return Ok(None);
        }
        let bytes = match read_small(&path) {
            // Trouble with reading, such as another program holding the file, is not damage. Too long a note is.
            Err(error) if !matches!(error.kind(), io::ErrorKind::FileTooLarge | io::ErrorKind::NotFound) => {
                return Err(error.into());
            }
            read => read.ok(),
        };
        bytes
            .and_then(|bytes| Release::read_own(bytes).ok())
            .filter(|noted| noted.product == product)
            .map(Some)
            .ok_or(Refusal::StateDamaged(product))
    }

    fn write_state(&self, release: &Release) -> io::Result<()> {
        let path = self.state(release.product);
        let new = path.with_extension("new");
        fs::create_dir_all(parent(&path))?;
        let mut file = OpenOptions::new().write(true).create(true).truncate(true).open(&new)?;
        file.write_all(&release.bytes)?;
        file.sync_all()?;
        drop(file);
        move_to(&new, &path)
    }

    fn state(&self, product: Product) -> PathBuf {
        self.root.join("_state").join(format!("{product}.fastsig"))
    }

    /// What is moved: the folder of the program, or for FastSetup its file.
    fn current(&self, product: Product) -> PathBuf {
        match product {
            Product::FastSetup => self.program(product).join("FastSetup.exe"),
            _ => self.program(product),
        }
    }

    fn old(&self, product: Product) -> PathBuf {
        match product {
            Product::FastSetup => self.program(product).join("FastSetup.old.exe"),
            _ => self.root.join("_old").join(product.name()),
        }
    }

    /// Moves something out of the way in one go. Deleting it piece by piece happens in the trash, where a rest does
    /// no harm.
    fn trash(&self, path: &Path) -> io::Result<()> {
        let trash = self.root.join("_trash");
        fs::create_dir_all(&trash)?;
        for number in 0..1000 {
            let to = trash.join(number.to_string());
            if !exists(&to)? {
                return move_to(path, &to);
            }
        }
        Err(io::Error::other("the trash is full"))
    }

    /// As far as possible. A program that is still running can be moved but not deleted; the next run does it.
    fn empty_trash(&self) {
        for entry in fs::read_dir(self.root.join("_trash")).into_iter().flatten().flatten() {
            let path = entry.path();
            let _ = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
        }
    }
}

/// Fails when a program or library in the folder is running. Windows may move the folder of a running program, which
/// would then miss the files it loads later. A file that is running cannot be opened for writing, so that is tried.
/// FastSetup itself is a file and not a folder; it loads nothing later and may be moved.
fn check_not_running(product: Product, folder: &Path) -> Result<(), Refusal> {
    if !folder.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        // Neither follows links.
        let (path, about) = (entry.path(), entry.metadata()?);
        if about.is_dir() {
            check_not_running(product, &path)?;
        // One that is write-protected cannot be asked this way.
        } else if about.is_file() && !about.permissions().readonly() {
            patiently(|| OpenOptions::new().write(true).open(&path)).map_err(|error| {
                if is_shared(&error) {
                    Refusal::InUse(product)
                } else {
                    error.into()
                }
            })?;
        }
    }
    Ok(())
}

/// "Sharing violation" of Windows, and what other systems say about a program that is running.
fn is_shared(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::ExecutableFileBusy || (cfg!(windows) && error.raw_os_error() == Some(32))
}

/// For moving a folder: Windows says "access denied" when a file in it is open.
fn in_use(product: Product, error: io::Error) -> Refusal {
    if error.kind() == io::ErrorKind::PermissionDenied || is_shared(&error) {
        Refusal::InUse(product)
    } else {
        error.into()
    }
}

fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn parent(path: &Path) -> &Path {
    path.parent().unwrap_or(path)
}

fn move_to(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| fs::rename(from, to))
}

/// Windows: a scanner that looks at new files holds them for a moment, so what is refused is tried again for two
/// seconds.
fn patiently<T>(work: impl Fn() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..10 {
        match work() {
            Err(error) if cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32)) => {
                thread::sleep(Duration::from_millis(200));
            }
            result => return result,
        }
    }
    work()
}

/// Reads a signed list, but never more than one may have.
pub fn read_small(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    copy_small(File::open(path)?, &mut bytes, MOST_RELEASE_BYTES)?;
    Ok(bytes)
}

/// Copies a file, but fails when it is longer than allowed.
pub fn copy_small(from: File, to: &mut impl Write, most: u64) -> io::Result<()> {
    if io::copy(&mut from.take(most + 1), to)? > most {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(())
}
