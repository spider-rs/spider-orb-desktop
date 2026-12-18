//! The whole updater against a server on this computer.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::time::Instant;

use sha2::{Digest as _, Sha256};

use super::*;

/// What the test server does for one path.
#[derive(Clone)]
enum Reply {
    Body(u16, Vec<u8>),
    /// Take the request and never answer.
    Silent,
}

/// Serve `routes` until the test ends. Returns the address to prefix paths with.
fn serve(routes: Vec<(&'static str, Reply)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                line.clear();
            }
            let path = first.split(' ').nth(1).unwrap_or("/").to_owned();
            let reply = routes
                .iter()
                .find(|(at, _)| *at == path)
                .map(|(_, reply)| reply.clone());
            match reply.unwrap_or(Reply::Body(404, Vec::new())) {
                Reply::Body(status, body) => {
                    let head = format!(
                        "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(&body);
                }
                Reply::Silent => held.push(stream),
            }
        }
    });
    base
}

fn sha(bytes: &[u8]) -> String {
    fetch::hex(&Sha256::digest(bytes))
}

fn feed_for(base: &str, version: &str, file: &[u8], sha256: &str) -> Reply {
    let body = json!({
        "version": version,
        "notes": "Better pictures.",
        "platforms": {
            feed::PLATFORM: {
                "url": format!("{base}/download"),
                "sha256": sha256,
                "size": file.len(),
            }
        }
    });
    Reply::Body(200, body.to_string().into_bytes())
}

/// A program that says it is `version`, as the app does.
fn program(version: &str) -> Vec<u8> {
    format!("#!/bin/sh\necho 'Spider Orb {version}'\n").into_bytes()
}

struct Setup {
    root: tempfile::TempDir,
    options: Options,
}

impl Setup {
    fn new(base: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let options = Options {
            current: Version::parse("0.2.0").unwrap(),
            program: root.path().join("program"),
            appimage: None,
            data: root.path().join("data"),
            feed: format!("{base}/latest.json"),
            requirement: "identifier \"cloud.spider.orb\"".into(),
            local_http: true,
            timeout: Duration::from_secs(2),
            // Only a check the test asks for runs, unless the test says otherwise.
            first_check: Duration::from_secs(3600),
            every: Duration::from_secs(3600),
        };
        Self { root, options }
    }

    fn apps(&self) -> PathBuf {
        let apps = self.root.path().join("apps");
        std::fs::create_dir_all(&apps).unwrap();
        apps
    }

    /// An AppImage of version 0.2.0, installed.
    #[cfg(unix)]
    fn appimage(&self) -> Place {
        use std::os::unix::fs::PermissionsExt;
        let file = self.apps().join("Spider-Orb.AppImage");
        std::fs::write(&file, program("0.2.0")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        Place::AppImage { file }
    }

    fn names_in_apps(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.apps())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

/// Wait until the status is what `done` wants, and give it back.
fn until(updater: &Updater, what: &str, done: impl Fn(&Status) -> bool) -> Status {
    let began = Instant::now();
    loop {
        let status = updater.status();
        if done(&status) {
            return status;
        }
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "gave up waiting for {what}: {status:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn settled(status: &Status) -> bool {
    !matches!(
        status,
        Status::Idle | Status::Checking | Status::Downloading { .. }
    )
}

#[cfg(unix)]
#[test]
fn an_appimage_is_found_downloaded_checked_and_put_in_place() {
    let new = program("0.3.0");
    let file = serve(vec![("/download", Reply::Body(200, new.clone()))]);
    let feed = serve(vec![(
        "/latest.json",
        feed_for(&file, "0.3.0", &new, &sha(&new)),
    )]);
    let setup = Setup::new(&feed);
    let place = setup.appimage();
    let updater = Updater::start_at(setup.options.clone(), Ok(place.clone()));
    updater.check_now();
    let ready = until(&updater, "the update to be ready", settled);
    assert_eq!(
        ready,
        Status::Ready {
            version: Version::parse("0.3.0").unwrap(),
            notes: "Better pictures.".into()
        }
    );
    // The new copy waits beside the app, out of sight.
    let names = setup.names_in_apps();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(
        names
            .iter()
            .any(|name| name.starts_with(".Spider-Orb.AppImage.new-"))
    );

    updater.install_on_quit();
    assert_eq!(std::fs::read(place.path()).unwrap(), new);
    assert_eq!(setup.names_in_apps(), ["Spider-Orb.AppImage"]);
    assert!(matches!(updater.status(), Status::Installed { .. }));
    // A second install has nothing to put in place.
    assert!(updater.install_and_restart().is_err());
}

#[cfg(unix)]
#[test]
fn a_download_that_does_not_match_changes_nothing() {
    let new = program("0.3.0");
    let file = serve(vec![("/download", Reply::Body(200, new.clone()))]);
    for (sha256, version) in [("0".repeat(64), "0.3.0"), (sha(&new), "0.4.0")] {
        let feed = serve(vec![(
            "/latest.json",
            feed_for(&file, version, &new, &sha256),
        )]);
        let setup = Setup::new(&feed);
        let place = setup.appimage();
        let updater = Updater::start_at(setup.options.clone(), Ok(place.clone()));
        updater.check_now();
        let status = until(&updater, "the check to end", settled);
        assert!(matches!(status, Status::Failed(_)), "{status:?}");
        assert_eq!(std::fs::read(place.path()).unwrap(), program("0.2.0"));
        assert_eq!(setup.names_in_apps(), ["Spider-Orb.AppImage"]);
        let left =
            std::fs::read_dir(setup.options.data.join("updates")).map_or(0, |dir| dir.count());
        assert_eq!(left, 0);
        updater.install_on_quit();
        assert_eq!(std::fs::read(place.path()).unwrap(), program("0.2.0"));
    }
}

#[test]
fn the_newest_version_already_running_is_up_to_date() {
    let feed = serve(vec![(
        "/latest.json",
        feed_for("http://127.0.0.1:1", "0.2.0", b"x", &sha(b"x")),
    )]);
    let setup = Setup::new(&feed);
    let updater = Updater::start_at(setup.options.clone(), Err(Blocked::Package));
    updater.check_now();
    assert_eq!(until(&updater, "the check", settled), Status::UpToDate);
}

#[test]
fn a_copy_that_cannot_update_itself_says_where_to_get_the_new_version() {
    let feed = serve(vec![(
        "/latest.json",
        feed_for("http://127.0.0.1:1", "0.3.0", b"x", &sha(b"x")),
    )]);
    let setup = Setup::new(&feed);
    let updater = Updater::start_at(setup.options.clone(), Err(Blocked::Package));
    updater.check_now();
    let status = until(&updater, "the check", settled);
    assert_eq!(
        status,
        Status::Manual {
            version: Version::parse("0.3.0").unwrap(),
            why: Blocked::Package.why()
        }
    );
    assert_eq!(updater.blocked(), Some(Blocked::Package));
}

#[test]
fn a_feed_that_fails_is_never_taken_for_up_to_date() {
    let base = serve(vec![
        ("/latest.json", Reply::Body(500, Vec::new())),
        ("/silent/latest.json", Reply::Silent),
    ]);
    for feed in [
        base.clone(),
        format!("{base}/silent"),
        "http://127.0.0.1:1".to_owned(),
    ] {
        // A check nobody asked for keeps quiet.
        let mut setup = Setup::new(&feed);
        setup.options.first_check = Duration::from_millis(10);
        let updater = Updater::start_at(setup.options.clone(), Err(Blocked::Package));
        std::thread::sleep(Duration::from_millis(100));
        let quiet = until(&updater, "the quiet check", |status| {
            *status != Status::Checking
        });
        assert_eq!(quiet, Status::Idle, "{feed}");

        // One the person asked for says what went wrong, inside the time limit.
        let asked = Instant::now();
        updater.check_now();
        let status = until(&updater, "the asked check", |status| {
            !matches!(status, Status::Idle | Status::Checking)
        });
        assert!(matches!(status, Status::Failed(_)), "{feed}: {status:?}");
        assert!(asked.elapsed() < Duration::from_secs(8), "{feed}");
    }
}

#[test]
fn with_updates_off_nothing_is_checked_until_the_person_asks() {
    let feed = serve(vec![(
        "/latest.json",
        feed_for("http://127.0.0.1:1", "0.2.0", b"x", &sha(b"x")),
    )]);
    let mut setup = Setup::new(&feed);
    setup.options.first_check = Duration::from_millis(10);
    save_settings(&setup.options.data, &json!({ "auto": false })).unwrap();
    let place = Place::AppImage {
        file: setup.apps().join("Spider-Orb.AppImage"),
    };
    let updater = Updater::start_at(setup.options.clone(), Ok(place));
    assert!(!updater.auto());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(updater.status(), Status::Idle);
    updater.check_now();
    assert_eq!(until(&updater, "the check", settled), Status::UpToDate);

    updater.set_auto(true);
    assert_eq!(settings(&setup.options.data)["auto"], json!(true));
}

#[test]
fn one_copy_at_a_time_checks_and_installs() {
    let feed = serve(vec![(
        "/latest.json",
        feed_for("http://127.0.0.1:1", "0.2.0", b"x", &sha(b"x")),
    )]);
    let setup = Setup::new(&feed);
    let updater = Updater::start_at(setup.options.clone(), Err(Blocked::Package));
    let other = updater.lock().expect("the lock is free");
    updater.check_now();
    let status = until(&updater, "the check", settled);
    assert!(
        matches!(&status, Status::Failed(why) if why.contains("Another copy")),
        "{status:?}"
    );
    drop(other);
    updater.check_now();
    assert_eq!(
        until(&updater, "the check", |status| *status == Status::UpToDate),
        Status::UpToDate
    );
}

#[test]
fn what_an_earlier_update_left_is_cleared_at_the_start() {
    let setup = Setup::new("http://127.0.0.1:1");
    let place = Place::AppImage {
        file: setup.apps().join("Spider-Orb.AppImage"),
    };
    std::fs::write(place.path(), b"app").unwrap();
    std::fs::write(place.beside("old"), b"old").unwrap();
    std::fs::create_dir_all(place.beside("new").join("inside")).unwrap();
    let part = setup
        .options
        .data
        .join("updates/0.3.0-1/Spider-Orb.AppImage");
    std::fs::create_dir_all(part.parent().unwrap()).unwrap();
    std::fs::write(&part, b"part").unwrap();
    std::fs::write(setup.apps().join("notes.txt"), b"mine").unwrap();

    let _updater = Updater::start_at(setup.options.clone(), Ok(place));
    let began = Instant::now();
    while setup.names_in_apps().len() > 2 && began.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(setup.names_in_apps(), ["Spider-Orb.AppImage", "notes.txt"]);
    assert!(!part.exists());
}

/// A real disk image with an app bundle in it, signed by nobody in particular.
#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::process::Command;

    fn run(program: &str, args: &[&str]) {
        let done = Command::new(program).args(args).output().unwrap();
        assert!(
            done.status.success(),
            "{program} {args:?}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
    }

    /// A bundle at `app` that says it is `version`, signed for itself under `identifier`.
    fn bundle(app: &Path, version: &str, identifier: &str) {
        use std::os::unix::fs::PermissionsExt;
        let macos = app.join("Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        let exe = macos.join("spider-orb");
        std::fs::write(&exe, program(version)).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let info = app.join("Contents").join("Info");
        let info = info.to_str().unwrap();
        for (key, value) in [
            ("CFBundleIdentifier", identifier),
            ("CFBundleExecutable", "spider-orb"),
            ("CFBundleShortVersionString", version),
            ("LSMinimumSystemVersion", "13.0"),
        ] {
            run("/usr/bin/defaults", &["write", info, key, value]);
        }
        run(
            "/usr/bin/codesign",
            &[
                "--force",
                "--sign",
                "-",
                "--identifier",
                identifier,
                app.to_str().unwrap(),
            ],
        );
    }

    fn image(root: &Path, version: &str, identifier: &str) -> Vec<u8> {
        let folder = root.join(format!("image-{version}-{identifier}"));
        bundle(&folder.join("Spider Orb.app"), version, identifier);
        let dmg = root.join(format!("{version}-{identifier}.dmg"));
        run(
            "/usr/bin/hdiutil",
            &[
                "create",
                "-quiet",
                "-volname",
                "Spider Orb",
                "-srcfolder",
                folder.to_str().unwrap(),
                "-format",
                "UDZO",
                dmg.to_str().unwrap(),
            ],
        );
        std::fs::read(dmg).unwrap()
    }

    #[test]
    fn a_mac_app_is_unpacked_checked_and_exchanged() {
        let scratch = tempfile::tempdir().unwrap();
        let ours = image(scratch.path(), "0.3.0", "cloud.spider.orb");
        let file = serve(vec![("/download", Reply::Body(200, ours.clone()))]);
        let feed = serve(vec![(
            "/latest.json",
            feed_for(&file, "0.3.0", &ours, &sha(&ours)),
        )]);
        let setup = Setup::new(&feed);
        let app = setup.apps().join("Spider Orb.app");
        bundle(&app, "0.2.0", "cloud.spider.orb");
        let place = Place::Mac { app: app.clone() };
        let updater = Updater::start_at(setup.options.clone(), Ok(place));
        updater.check_now();
        let status = until(&updater, "the update to be ready", settled);
        assert!(matches!(status, Status::Ready { .. }), "{status:?}");
        updater.install_on_quit();
        let said = Command::new(app.join("Contents/MacOS/spider-orb"))
            .arg("--version")
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&said.stdout).trim(),
            "Spider Orb 0.3.0"
        );
        // The old app waits beside the new one until the next start.
        let names = setup.names_in_apps();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(
            names
                .iter()
                .any(|name| name.starts_with(".Spider Orb.app.old-"))
        );
    }

    #[test]
    fn a_mac_app_signed_by_anyone_else_is_refused() {
        let scratch = tempfile::tempdir().unwrap();
        let theirs = image(scratch.path(), "0.3.0", "com.example.other");
        let file = serve(vec![("/download", Reply::Body(200, theirs.clone()))]);
        let feed = serve(vec![(
            "/latest.json",
            feed_for(&file, "0.3.0", &theirs, &sha(&theirs)),
        )]);
        let setup = Setup::new(&feed);
        let app = setup.apps().join("Spider Orb.app");
        bundle(&app, "0.2.0", "cloud.spider.orb");
        let updater = Updater::start_at(setup.options.clone(), Ok(Place::Mac { app }));
        updater.check_now();
        let status = until(&updater, "the check", settled);
        assert_eq!(
            status,
            Status::Failed("The update is not signed by Spider.".into())
        );
        assert_eq!(setup.names_in_apps(), ["Spider Orb.app"]);
    }
}

/// The real release files, fetched from GitHub. Run with `cargo test -- --ignored`.
mod live {
    use super::*;

    const DMG: &str = "Spider-Orb-0.1.0-arm64.dmg";
    const DMG_SHA: &str = "706cde91a89a01245b867435f9ec2473962ead2536986e9a97037752a5ca15d7";
    const DMG_SIZE: u64 = 11_246_630;

    fn release() -> Release {
        Release {
            version: Version([0, 1, 0]),
            notes: String::new(),
            url: format!("{}v0.1.0/{DMG}", feed::DOWNLOADS),
            sha256: DMG_SHA.into(),
            size: DMG_SIZE,
        }
    }

    #[test]
    #[ignore = "reaches GitHub"]
    fn a_release_file_comes_through_github_redirects_whole() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = fetch::client(Duration::from_secs(30), false).unwrap();
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join(DMG);
        runtime
            .block_on(fetch::download(&client, &release(), &to, |_| {}))
            .unwrap();
        assert_eq!(std::fs::metadata(&to).unwrap().len(), DMG_SIZE);

        // A checksum that is off by one digit leaves nothing behind.
        let mut wrong = release();
        wrong.sha256.replace_range(0..1, "0");
        let to = root.path().join("wrong.dmg");
        let refused = runtime.block_on(fetch::download(&client, &wrong, &to, |_| {}));
        assert!(refused.is_err());
        assert!(!to.exists());
    }

    /// The whole Mac update with the signed 0.1.0 app in place of a newer one: the
    /// Developer ID check is the one every copy of the app makes.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "reaches GitHub"]
    fn the_signed_app_from_github_passes_every_check_and_goes_in() {
        let feed = json!({
            "version": "0.1.0",
            "platforms": { feed::PLATFORM: { "url": release().url, "sha256": DMG_SHA, "size": DMG_SIZE } }
        });
        let base = serve(vec![(
            "/latest.json",
            Reply::Body(200, feed.to_string().into_bytes()),
        )]);
        let mut setup = Setup::new(&base);
        setup.options.current = Version([0, 0, 9]);
        setup.options.requirement = REQUIREMENT.into();
        setup.options.timeout = Duration::from_secs(30);
        let app = setup.apps().join("Spider Orb.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        let updater = Updater::start_at(setup.options.clone(), Ok(Place::Mac { app: app.clone() }));
        updater.check_now();
        let status = until(&updater, "the real update", settled);
        assert!(matches!(status, Status::Ready { .. }), "{status:?}");
        updater.install_on_quit();
        let said = std::process::Command::new(app.join("Contents/MacOS/spider-orb"))
            .arg("--version")
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&said.stdout).trim(),
            "Spider Orb 0.1.0"
        );
    }
}
