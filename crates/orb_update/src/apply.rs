//! Readying a downloaded update beside the app, and putting it in the app's place.
//!
//! The slow and fallible work happens while the app runs: unpacking, the signature
//! check and a test start of the new program. What is left for the moment the app
//! quits is one rename, or on Windows starting the installer.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::feed::Version;
use crate::place::Place;

/// What a Mac bundle must satisfy to be ours: Apple's anchor, our bundle id, and a
/// Developer ID certificate of our team.
pub const REQUIREMENT: &str = "anchor apple generic and identifier \"cloud.spider.orb\" \
    and certificate leaf[subject.OU] = \"G6DCWZ8Y4Q\" \
    and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
    and certificate leaf[field.1.2.840.113635.100.6.1.13] exists";

/// What `spider-orb --version` prints before the number.
const NAME: &str = "Spider Orb";

/// An update that is ready to take the app's place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Staged {
    pub version: Version,
    /// The new app beside the old one, or on Windows the installer.
    pub path: PathBuf,
}

/// Run a system program and give back what it printed, when it succeeded.
fn output(program: &str, args: &[&std::ffi::OsStr]) -> Result<String, String> {
    let ran = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not run {program}: {error}"))?;
    if ran.status.success() {
        Ok(String::from_utf8_lossy(&ran.stdout).trim().to_owned())
    } else {
        let said = String::from_utf8_lossy(&ran.stderr);
        let last = said
            .trim()
            .lines()
            .last()
            .unwrap_or("no reason given")
            .to_owned();
        Err(format!("{program} failed: {last}"))
    }
}

/// Check that `program` starts and is the version the feed named.
fn starts_as(program: &Path, version: Version, env: &[(&str, &str)]) -> Result<(), String> {
    let ran = Command::new(program)
        .arg("--version")
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|error| format!("The new version does not start: {error}"))?;
    let said = String::from_utf8_lossy(&ran.stdout);
    if said.trim() == format!("{NAME} {version}") {
        Ok(())
    } else {
        Err(format!("The download is not version {version}."))
    }
}

/// Put the downloaded update beside the app and check it there.
pub(crate) fn stage(
    place: &Place,
    download: &Path,
    version: Version,
    requirement: &str,
) -> Result<Staged, String> {
    let path = match place {
        Place::Mac { .. } => stage_mac(place, download, version, requirement)?,
        Place::AppImage { .. } => stage_appimage(place, download, version)?,
        // Nothing about the installer can be checked before it runs.
        Place::Windows { .. } => download.to_owned(),
    };
    Ok(Staged { version, path })
}

fn stage_appimage(place: &Place, download: &Path, version: Version) -> Result<PathBuf, String> {
    let copy = place.beside("new");
    let ready = (|| {
        let failed = |error: std::io::Error| format!("Could not copy the update: {error}");
        std::fs::copy(download, &copy).map_err(failed)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o755))
                .map_err(failed)?;
        }
        // Unpacked to a temporary folder for the test, so that it starts without FUSE.
        starts_as(&copy, version, &[("APPIMAGE_EXTRACT_AND_RUN", "1")])
    })();
    if ready.is_err() {
        let _ = std::fs::remove_file(&copy);
    }
    ready.map(|()| copy)
}

fn stage_mac(
    place: &Place,
    dmg: &Path,
    version: Version,
    requirement: &str,
) -> Result<PathBuf, String> {
    let mount = dmg.with_extension("mount");
    std::fs::create_dir_all(&mount)
        .map_err(|error| format!("Could not open the update: {error}"))?;
    let attach = [
        "attach".as_ref(),
        "-nobrowse".as_ref(),
        "-readonly".as_ref(),
        "-noautoopen".as_ref(),
        "-mountpoint".as_ref(),
        mount.as_os_str(),
        dmg.as_os_str(),
    ];
    output("/usr/bin/hdiutil", &attach)?;
    let copy = place.beside("new");
    let copied = (|| {
        let app = std::fs::read_dir(&mount)
            .map_err(|error| format!("Could not open the update: {error}"))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext == "app"))
            .ok_or("The update holds no app.")?;
        output("/usr/bin/ditto", &[app.as_os_str(), copy.as_os_str()]).map(drop)
    })();
    let detach = |force: bool| {
        let mut args = vec!["detach".as_ref(), mount.as_os_str()];
        if force {
            args.push("-force".as_ref());
        }
        output("/usr/bin/hdiutil", &args)
    };
    if detach(false).is_err() {
        let _ = detach(true);
    }
    let _ = std::fs::remove_dir(&mount);
    let checked = copied.and_then(|()| check_mac(&copy, version, requirement));
    if checked.is_err() {
        let _ = std::fs::remove_dir_all(&copy);
    }
    checked.map(|()| copy)
}

/// The new bundle is ours, runs on this Mac, and starts as the version the feed named.
fn check_mac(app: &Path, version: Version, requirement: &str) -> Result<(), String> {
    let requirement = format!("-R={requirement}");
    let verify = [
        "--verify".as_ref(),
        "--deep".as_ref(),
        "--strict".as_ref(),
        requirement.as_ref(),
        app.as_os_str(),
    ];
    output("/usr/bin/codesign", &verify)
        .map_err(|_| "The update is not signed by Spider.".to_owned())?;
    let system = output("/usr/bin/sw_vers", &["-productVersion".as_ref()])?;
    if let Some(needed) = bundle_value(app, "LSMinimumSystemVersion")
        && older(&system, &needed)
    {
        return Err(format!("The new version needs macOS {needed} or later."));
    }
    starts_as(&app.join("Contents/MacOS/spider-orb"), version, &[])
}

/// One value of a bundle's Info property list. `defaults` takes its path without the
/// file's extension.
fn bundle_value(app: &Path, key: &str) -> Option<String> {
    let info = app.join("Contents").join("Info");
    output(
        "/usr/bin/defaults",
        &["read".as_ref(), info.as_os_str(), key.as_ref()],
    )
    .ok()
}

/// Whether the system version `have` is older than `need`. Both are written as macOS
/// writes them: 13, 13.0 or 15.6.1.
fn older(have: &str, need: &str) -> bool {
    let numbers = |text: &str| -> Vec<u64> {
        text.split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    };
    let (mut have, mut need) = (numbers(have), numbers(need));
    let long = have.len().max(need.len());
    have.resize(long, 0);
    need.resize(long, 0);
    have < need
}

/// Put a staged update in the app's place. `restart` starts the new version as well.
/// On Windows the installer does both once this app has quit.
pub(crate) fn apply(place: &Place, staged: &Staged, restart: bool) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("Could not install the update: {error}");
    match place {
        Place::Mac { app } => {
            // Someone may have put this version or a newer one in place since.
            let installed = bundle_value(app, "CFBundleShortVersionString");
            if installed.and_then(|text| Version::parse(&text)) >= Some(staged.version) {
                return Err("This version is already installed.".into());
            }
            swap(&staged.path, app).map_err(failed)?;
            // The old app is where the new one was. The next start clears it.
            let _ = std::fs::rename(&staged.path, place.beside("old"));
            if restart {
                let _ = Command::new("/usr/bin/open").arg("-n").arg(app).spawn();
            }
            Ok(())
        }
        Place::AppImage { file } => {
            std::fs::rename(&staged.path, file).map_err(failed)?;
            if restart {
                let _ = Command::new(file)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
            }
            Ok(())
        }
        Place::Windows { exe } => {
            let folder = exe.parent().unwrap_or(Path::new("."));
            installer(&staged.path, folder, restart)
                .spawn()
                .map(drop)
                .map_err(|error| format!("Could not start the installer: {error}"))
        }
    }
}

/// The installer, run without a window. It waits for this app to let go of its program
/// before it writes the new one: see `scripts/windows-installer.nsi`.
fn installer(setup: &Path, folder: &Path, restart: bool) -> Command {
    let mut command = Command::new(setup);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(installer_args(restart));
    let folder = format!("/D={}", folder.display());
    // The folder goes last and without quotes, even with a space in it, as the
    // installer reads it.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::raw_arg(&mut command, folder);
    #[cfg(not(windows))]
    command.arg(folder);
    command
}

fn installer_args(restart: bool) -> Vec<String> {
    let mut args = vec!["/S".to_owned(), "/UPDATE".to_owned()];
    if restart {
        args.push("/RESTART".to_owned());
    }
    args
}

/// Exchange two paths in one step, so that the app's path always holds a whole app.
#[cfg(target_os = "macos")]
fn swap(a: &Path, b: &Path) -> std::io::Result<()> {
    use std::ffi::{CString, c_char, c_int, c_uint};
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> c_int;
    }
    const RENAME_SWAP: c_uint = 0x2;
    let a = CString::new(a.as_os_str().as_bytes())?;
    let b = CString::new(b.as_os_str().as_bytes())?;
    // SAFETY: both are valid strings that end in a zero, and they live past the call.
    let done = unsafe { renamex_np(a.as_ptr(), b.as_ptr(), RENAME_SWAP) };
    if done == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "macos"))]
fn swap(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("only a Mac app is exchanged"))
}

/// Clear what an earlier update left: copies beside the app, and downloads.
pub(crate) fn clean(place: Option<&Place>, downloads: &Path) {
    if let Some(place) = place
        && let Ok(entries) = std::fs::read_dir(place.folder())
    {
        for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
            if place.is_beside(&path) {
                clean_one(&path);
            }
        }
    }
    let _ = std::fs::remove_dir_all(downloads);
}

/// Delete a file or a folder. A Windows program still in use cannot be deleted, and is
/// tried again at the next start.
pub(crate) fn clean_one(path: &Path) {
    let is_folder = std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir());
    let _ = if is_folder {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_versions_compare_as_numbers() {
        assert!(older("12.7", "13.0"));
        assert!(!older("13", "13.0"));
        assert!(!older("15.6.1", "13.0"));
        assert!(older("13.0", "13.0.1"));
    }

    #[test]
    fn the_installer_is_run_silently_and_told_where_to_install() {
        assert_eq!(installer_args(false), ["/S", "/UPDATE"]);
        assert_eq!(installer_args(true), ["/S", "/UPDATE", "/RESTART"]);
        // On Windows the folder is passed as it is, which the list of arguments leaves out.
        #[cfg(not(windows))]
        {
            let command = installer(Path::new("setup.exe"), Path::new("C:/Spider Orb"), false);
            let last = command
                .get_args()
                .last()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            assert_eq!(last, "/D=C:/Spider Orb");
        }
    }
}
