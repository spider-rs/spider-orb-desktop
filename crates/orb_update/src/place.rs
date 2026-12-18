//! Where the running app is installed, and whether it can replace itself there.

use std::path::{Path, PathBuf};

/// An installed app that can replace itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// A Mac app bundle, such as `/Applications/Spider Orb.app`.
    Mac { app: PathBuf },
    /// A Windows program put in place by the installer.
    Windows { exe: PathBuf },
    /// A Linux AppImage.
    AppImage { file: PathBuf },
}

/// Why this copy of the app cannot replace itself. Such a copy still learns of new
/// versions and links to them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    /// Built from source and run from the build folder. Nothing is checked for.
    Development,
    /// Run from the disk image it came in.
    DiskImage,
    /// macOS runs it from a hidden read-only copy, as for an app opened straight from
    /// the Downloads folder.
    Translocated,
    /// The folder it is in cannot be changed by this account.
    ReadOnly,
    /// Installed by the system's package manager, which updates it.
    Package,
}

impl Blocked {
    /// What the person can do, for the line that offers the new version.
    pub fn why(self) -> &'static str {
        match self {
            Self::Development => "This copy was built from source.",
            Self::DiskImage => "Move the app to Applications to get updates by itself.",
            Self::Translocated => "Move the app to Applications to get updates by itself.",
            Self::ReadOnly => "The app's folder cannot be changed from this account.",
            Self::Package => "Update it with your package manager, or download it.",
        }
    }
}

impl Place {
    /// Find where `program`, the running program, is installed. `appimage` is the
    /// `APPIMAGE` variable an AppImage sets.
    pub fn find(program: &Path, appimage: Option<&Path>) -> Result<Self, Blocked> {
        let in_build = program
            .components()
            .any(|part| part.as_os_str() == "target");
        if cfg!(target_os = "macos") {
            mac(program)
        } else if cfg!(target_os = "windows") {
            if in_build {
                return Err(Blocked::Development);
            }
            let folder = program.parent().ok_or(Blocked::Development)?;
            // Only the installer leaves this beside the program.
            if !folder.join("uninstall.exe").is_file() {
                return Err(Blocked::Development);
            }
            writable(folder)?;
            Ok(Self::Windows {
                exe: program.to_owned(),
            })
        } else {
            match appimage {
                Some(file) if file.is_file() => {
                    writable(file.parent().ok_or(Blocked::ReadOnly)?)?;
                    Ok(Self::AppImage {
                        file: file.to_owned(),
                    })
                }
                _ if program.starts_with("/usr") => Err(Blocked::Package),
                _ => Err(Blocked::Development),
            }
        }
    }

    /// The path that is replaced.
    pub fn path(&self) -> &Path {
        match self {
            Self::Mac { app } => app,
            Self::Windows { exe } => exe,
            Self::AppImage { file } => file,
        }
    }

    /// The folder the app is in, where new copies are put before they take its place.
    pub fn folder(&self) -> &Path {
        self.path().parent().unwrap_or(Path::new("."))
    }

    /// A name beside the app for a copy of it, which starts with a dot so that it stays
    /// out of sight. `what` is `new` or `old`.
    pub fn beside(&self, what: &str) -> PathBuf {
        let name = self
            .path()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let moment = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        self.folder()
            .join(format!(".{name}.{what}-{}-{moment}", std::process::id()))
    }

    /// Whether `path` is a copy that [`Place::beside`] named.
    pub fn is_beside(&self, path: &Path) -> bool {
        let name = self
            .path()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let Some(other) = path.file_name().map(|name| name.to_string_lossy()) else {
            return false;
        };
        ["new", "old"]
            .iter()
            .any(|what| other.starts_with(&format!(".{name}.{what}-")))
    }
}

fn mac(program: &Path) -> Result<Place, Blocked> {
    let app = program
        .parent()
        .filter(|folder| folder.ends_with("Contents/MacOS"))
        .and_then(|folder| folder.parent()?.parent())
        .filter(|app| app.extension().is_some_and(|ext| ext == "app"))
        .ok_or(Blocked::Development)?;
    if app
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation")
    {
        return Err(Blocked::Translocated);
    }
    let folder = app.parent().ok_or(Blocked::ReadOnly)?;
    match writable(folder) {
        Err(_) if app.starts_with("/Volumes") => Err(Blocked::DiskImage),
        other => other.map(|()| Place::Mac {
            app: app.to_owned(),
        }),
    }
}

/// The surest test of whether a folder can be changed is to change it. The test file is
/// always new, so nothing already there, a link above all, is written through.
fn writable(folder: &Path) -> Result<(), Blocked> {
    let probe = folder.join(format!(".spider-orb-write-test-{}", std::process::id()));
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe);
    match made {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(_) => Err(Blocked::ReadOnly),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_app_is_found_by_its_bundle() {
        let root = tempfile::tempdir().unwrap();
        let program = root.path().join("Spider Orb.app/Contents/MacOS/spider-orb");
        assert_eq!(
            Place::find(&program, None),
            Ok(Place::Mac {
                app: root.path().join("Spider Orb.app")
            })
        );
        let loose = root.path().join("target/release/spider-orb");
        assert_eq!(Place::find(&loose, None), Err(Blocked::Development));
        let moved = Path::new("/private/var/folders/x/AppTranslocation/1/d/Spider Orb.app");
        assert_eq!(
            Place::find(&moved.join("Contents/MacOS/spider-orb"), None),
            Err(Blocked::Translocated)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_folder_that_cannot_be_changed_blocks_updates() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let program = root.path().join("Spider Orb.app/Contents/MacOS/spider-orb");
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        let found = Place::find(&program, None);
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(found, Err(Blocked::ReadOnly));
    }

    #[test]
    fn copies_beside_the_app_are_named_so_they_can_be_found_again() {
        let place = Place::AppImage {
            file: PathBuf::from("/home/a/Apps/Spider-Orb.AppImage"),
        };
        let new = place.beside("new");
        assert_eq!(new.parent(), Some(Path::new("/home/a/Apps")));
        assert!(place.is_beside(&new));
        assert!(place.is_beside(&place.beside("old")));
        assert!(!place.is_beside(place.path()));
        assert!(!place.is_beside(Path::new("/home/a/Apps/.Spider-Orb.AppImage.part")));
    }
}
