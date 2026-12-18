//! The app is open source and shipped to people, so it must build from public code
//! alone. This reads Cargo.lock and fails on any package that is not from crates.io
//! or this workspace.

const LOCK: &str = include_str!("../../../Cargo.lock");
const WORKSPACE: &[&str] = &[
    "orb_api",
    "orb_app",
    "orb_core",
    "orb_fixture",
    "orb_update",
];
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

fn field<'a>(package: &'a str, name: &str) -> Option<&'a str> {
    package.lines().find_map(|line| {
        line.strip_prefix(name)?
            .strip_prefix(" = \"")?
            .strip_suffix('"')
    })
}

#[test]
fn every_dependency_is_public() {
    let mut seen = 0;
    for package in LOCK.split("[[package]]").skip(1) {
        let name = field(package, "name").expect("a package has a name");
        seen += 1;
        match field(package, "source") {
            Some(source) => assert_eq!(source, CRATES_IO, "{name} is not from crates.io"),
            None => assert!(
                WORKSPACE.contains(&name),
                "{name} is a path outside this workspace"
            ),
        }
        assert!(!name.contains("private"), "{name} looks like private code");
    }
    assert!(seen > WORKSPACE.len());
}
