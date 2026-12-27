use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use sha2::{Digest, Sha256};
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::Problem;
use crate::manifest::Package;

const LOG: &str = "setup.log";
const READ_SIZE: usize = 64 * 1024;

/// Setup's own codes for a "no" before and while it installs.
const CANCELLED: [i32; 2] = [2, 5];

/// A checked installer. Setup reads its own file again when it asks for administrator rights, so
/// nobody may change it before that. The open file sees to it.
pub struct Installer {
    path: PathBuf,
    _unchangeable: File,
}

impl Installer {
    /// Uses the one that is there already, or has `download` hand its bytes to the function it
    /// gets.
    pub(crate) fn get(
        package: &Package,
        folder: &Path,
        download: impl FnOnce(&mut dyn FnMut(&[u8]) -> io::Result<()>) -> Result<(), Problem>,
    ) -> Result<Installer, Problem> {
        let path = folder.join(&package.name);
        if let Ok(installer) = Installer::open(path.clone(), package) {
            return Ok(installer);
        }
        fs::create_dir_all(folder).map_err(Problem::Disk)?;
        let received = save(&path, download);
        let installer = received.and_then(|()| Installer::open(path.clone(), package));
        installer.inspect_err(|_| {
            let _ = fs::remove_file(&path);
        })
    }

    fn open(path: PathBuf, package: &Package) -> Result<Installer, Problem> {
        let mut file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .map_err(Problem::Disk)?;
        let has_right_size = file.metadata().map_err(Problem::Disk)?.len() == package.size;
        if !has_right_size
            || !sha256(&mut file)
                .map_err(Problem::Disk)?
                .eq_ignore_ascii_case(&package.sha256)
        {
            return Err(Problem::Damaged);
        }
        Ok(Installer {
            path,
            _unchangeable: file,
        })
    }

    /// Starts Setup with the rights of the app. It asks for more itself, which is also how it
    /// can start the app again without them.
    pub fn start(self) -> Result<RunningSetup, Problem> {
        let log = self.path.with_file_name(LOG);
        let setup = Command::new(&self.path)
            .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATE=1"])
            .arg(format!("/LOG={}", log.display()))
            .spawn()
            .map_err(Problem::Start)?;
        Ok(RunningSetup {
            setup,
            _installer: self,
        })
    }
}

/// Setup asks the app to end once it has the user's permission. As long as the app runs, it is
/// worth waiting for a "no".
pub struct RunningSetup {
    setup: Child,
    _installer: Installer,
}

impl RunningSetup {
    /// Blocks until Setup ends, so it usually returns only if nothing was installed.
    pub fn wait(mut self) -> Result<(), Problem> {
        let status = self.setup.wait().map_err(Problem::Start)?;
        match status.code().unwrap_or(-1) {
            0 => Ok(()),
            code if CANCELLED.contains(&code) => Err(Problem::Declined),
            code => Err(Problem::Setup(code)),
        }
    }
}

/// Deletes installers that are no longer needed. One that is still in use stays for the next time.
pub fn clear_downloads(folder: &Path) {
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        if file.path().extension().is_some_and(|e| e == "exe") {
            let _ = fs::remove_file(file.path());
        }
    }
}

fn save(
    path: &Path,
    download: impl FnOnce(&mut dyn FnMut(&[u8]) -> io::Result<()>) -> Result<(), Problem>,
) -> Result<(), Problem> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .share_mode(0)
        .open(path)
        .map_err(Problem::Disk)?;
    download(&mut |part| file.write_all(part))
}

fn sha256(file: &mut File) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; READ_SIZE];
    loop {
        let length = file.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        hash.update(&buffer[..length]);
    }
    let hash = hash.finalize();
    let mut text = String::with_capacity(hash.len() * 2);
    for byte in hash {
        let _ = write!(text, "{byte:02x}");
    }
    Ok(text)
}
