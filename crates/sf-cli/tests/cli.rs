use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const SEED: &str = r#"{"entries":[{"id":"m-1-1","kind":"note","text":"keep me","pinned":false,"created_ms":1,"updated_ms":1}],"next_seq":1}"#;

struct Home(PathBuf);

impl Home {
    fn new(name: &str, memo: &str) -> Self {
        let root = std::env::temp_dir().join(format!("sf-cli-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = root.join(".cache").join("starfall");
        fs::create_dir_all(&store).unwrap();
        fs::write(store.join("memo.json"), memo).unwrap();
        Self(root)
    }

    fn memo(&self) -> String {
        fs::read_to_string(self.0.join(".cache/starfall/memo.json")).unwrap()
    }

    fn files(&self) -> Vec<PathBuf> {
        let mut pending = vec![self.0.clone()];
        let mut files = Vec::new();
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path.clone());
                }
                files.push(path);
            }
        }
        files.sort();
        files
    }

    fn starfall(&self, args: &[&str]) -> Output {
        starfall(args, Some(&self.0))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn starfall(args: &[&str], home: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_starfall"));
    command.args(args);
    match home {
        Some(home) => command.env("HOME", home).env("USERPROFILE", home),
        None => command.env_remove("HOME").env_remove("USERPROFILE"),
    };
    command.output().unwrap()
}

#[test]
fn help_and_rejected_arguments_have_no_side_effect() {
    let home = Home::new("side-effects", SEED);
    let before = home.files();
    for (args, succeeds) in [
        (&["memo", "clear", "--help"][..], true),
        (&["run", "-h"][..], true),
        (&["memo", "clear", "--al"][..], false),
        (&["doctor", "--bogus"][..], false),
    ] {
        let out = home.starfall(args);
        assert_eq!(out.status.success(), succeeds, "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).starts_with("Usage:"),
            succeeds,
            "{args:?}"
        );
        assert_eq!(home.memo(), SEED, "{args:?}");
        assert_eq!(home.files(), before, "{args:?}");
    }
    assert!(home.starfall(&["memo", "clear"]).status.success());
    assert!(!home.memo().contains("keep me"));
}

#[test]
fn memo_commands_fail_when_the_store_cannot_be_used() {
    let home = Home::new("corrupt", "not json");
    for args in [
        &["memo"][..],
        &["memo", "add", "text"][..],
        &["memo", "clear", "--all"][..],
    ] {
        assert!(!home.starfall(args).status.success(), "{args:?}");
        assert_eq!(home.memo(), "not json", "{args:?}");
    }
    for args in [&["memo", "add", "text"][..], &["memo", "list"][..]] {
        assert!(!starfall(args, None).status.success(), "{args:?}");
    }
}
