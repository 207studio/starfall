use serde::{Deserialize, Serialize};
use sf_protocol::{EngineStatus, EngineTransport};
use std::{
    env,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct EngineManifest {
    pub id: String,
    pub display_name: String,
    pub binary: String,
    pub transport: EngineTransport,
    #[serde(default)]
    pub args: Vec<String>,
    pub endpoint: Option<String>,
    pub priority: u32,
    pub subscription_zero_token: bool,
    #[serde(default)]
    pub auth_hints: Vec<String>,
    #[serde(default)]
    pub supports_image: bool,
    pub model_flag: Option<String>,
    #[serde(default)]
    pub wire: WireDialect,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WireDialect {
    #[default]
    Standard,
    Pi,
}

#[derive(Debug, Clone)]
pub struct EngineRegistry(Vec<EngineManifest>);

impl EngineRegistry {
    pub fn from_manifests(manifests: Vec<EngineManifest>) -> Self {
        Self(manifests)
    }

    pub fn builtin() -> Self {
        let sources = [
            include_str!("../manifests/codex.toml"),
            include_str!("../manifests/claude-code.toml"),
            include_str!("../manifests/gemini.toml"),
            include_str!("../manifests/antigravity.toml"),
            include_str!("../manifests/opencode.toml"),
            include_str!("../manifests/pi.toml"),
            include_str!("../manifests/aether.toml"),
            include_str!("../manifests/ollama.toml"),
            include_str!("../manifests/vllm.toml"),
            include_str!("../manifests/demo.toml"),
        ];
        Self(
            sources
                .iter()
                .map(|s| toml::from_str(s).expect("invalid built-in engine manifest"))
                .collect(),
        )
    }

    pub fn iter(&self) -> impl Iterator<Item = &EngineManifest> {
        self.0.iter()
    }

    pub fn get(&self, id: &str) -> Option<&EngineManifest> {
        self.iter().find(|manifest| manifest.id == id)
    }

    pub fn discover_all(&self) -> Vec<EngineStatus> {
        let host = HostEnv::current();
        self.iter().map(|m| probe(m, &host)).collect()
    }

    pub fn auto_select(&self) -> Option<&EngineManifest> {
        self.get(&EngineProbe::auto_select(&self.discover_all())?.id)
    }
}

pub struct EngineProbe;

impl EngineProbe {
    pub fn discover_all() -> Vec<EngineStatus> {
        EngineRegistry::builtin().discover_all()
    }

    pub fn auto_select(statuses: &[EngineStatus]) -> Option<&EngineStatus> {
        statuses
            .iter()
            .filter(|s| s.installed && s.auth_ready && s.subscription_zero_token)
            .max_by_key(|s| s.priority)
    }
}

const FAST_MODELS: [(&str, &str); 2] = [("aether", "gpt-6-luna"), ("codex", "gpt-6.2-sol")];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineSelection<'a> {
    pub engine: Option<&'a str>,
    pub model: Option<&'static str>,
}

pub fn select_engine<'a>(
    engines: &[EngineStatus],
    recommended: Option<&'a str>,
    preferred: Option<&'a str>,
    fast: bool,
) -> EngineSelection<'a> {
    let ready = |id: &str| {
        engines
            .iter()
            .any(|s| s.id == id && s.installed && s.auth_ready)
    };
    let automatic = || {
        if !fast {
            None
        } else if ready("aether") {
            Some("aether")
        } else {
            recommended.filter(|id| *id == "codex" && ready(id))
        }
    };
    let engine = preferred.filter(|id| ready(id)).or_else(automatic);
    let model = engine.filter(|_| fast).and_then(|engine| {
        FAST_MODELS
            .iter()
            .find_map(|&(id, model)| (id == engine).then_some(model))
    });
    EngineSelection { engine, model }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct HostEnv {
    pub paths: Vec<PathBuf>,
    pub home: Option<PathBuf>,
    pub exe_dir: Option<PathBuf>,
    pub aether_bin: Option<PathBuf>,
    pub aether_oauth_forced: bool,
}

impl HostEnv {
    pub fn current() -> Self {
        let var = |name| env::var_os(name).filter(|value| !value.is_empty());
        Self {
            paths: var("PATH")
                .map(|p| env::split_paths(&p).collect())
                .unwrap_or_default(),
            home: env::home_dir(),
            exe_dir: env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_owned)),
            aether_bin: var("CONSTELLATION_AETHER_BIN").map(PathBuf::from),
            aether_oauth_forced: var("AETHER_OAUTH_READY").is_some_and(|value| value == "1"),
        }
    }
}

fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    meta.is_file()
}

fn runnable(path: PathBuf) -> Option<PathBuf> {
    #[cfg(windows)]
    for extension in ["exe", "cmd", "bat"] {
        let mut candidate = path.clone().into_os_string();
        candidate.push(".");
        candidate.push(extension);
        let candidate = PathBuf::from(candidate);
        if executable(&candidate) {
            return Some(candidate);
        }
    }
    executable(&path).then_some(path)
}

pub(crate) fn resolve_binary(manifest: &EngineManifest, host: &HostEnv) -> Option<PathBuf> {
    let binary = Path::new(&manifest.binary);
    if binary.components().count() > 1 {
        return runnable(binary.to_owned());
    }
    let aether = manifest.transport == EngineTransport::AetherBridge && manifest.binary == "aether";
    let within = |dir: &Path| runnable(dir.join(binary));
    if aether {
        let bundled = host.aether_bin.clone().and_then(runnable).or_else(|| {
            let dir = host.exe_dir.as_deref()?;
            within(dir).or_else(|| dir.parent().and_then(within))
        });
        if bundled.is_some() {
            return bundled;
        }
    }
    host.paths
        .iter()
        .filter(|dir| !dir.as_os_str().is_empty())
        .find_map(|dir| within(dir))
        .or_else(|| {
            let home = host.home.as_deref().filter(|_| aether)?;
            within(&home.join(".local").join("bin"))
        })
}

const AETHER_VAULT_PATHS: [&str; 2] = [
    "Library/Application Support/aether/vault/vault.enc.json",
    ".local/share/aether/vault/vault.enc.json",
];

const AETHER_OAUTH_MARKERS: [&str; 3] = [
    ".codex/auth.json",
    ".claude/.credentials.json",
    ".207-harness/accounts",
];

pub fn aether_oauth_ready(home: Option<&Path>) -> bool {
    home.is_some_and(|base| {
        let present = |relative: &&str| base.join(relative).exists();
        AETHER_VAULT_PATHS.iter().any(present) && AETHER_OAUTH_MARKERS.iter().any(present)
    })
}

fn probe(manifest: &EngineManifest, host: &HostEnv) -> EngineStatus {
    let home = host.home.as_deref();
    let oauth_backed = manifest.transport == EngineTransport::AetherBridge
        && (host.aether_oauth_forced || aether_oauth_ready(home));
    let builtin = manifest.transport == EngineTransport::BuiltinDemo;
    let resolved_path = if builtin {
        None
    } else {
        resolve_binary(manifest, host)
    };
    let installed = builtin || resolved_path.is_some();
    let auth_ready = installed
        && (oauth_backed
            || manifest.auth_hints.is_empty()
            || manifest
                .auth_hints
                .iter()
                .any(|hint| match hint.strip_prefix("~/") {
                    Some(relative) => home.is_some_and(|base| base.join(relative).exists()),
                    None => Path::new(hint).exists(),
                }));
    EngineStatus {
        id: manifest.id.clone(),
        display_name: manifest.display_name.clone(),
        binary: manifest.binary.clone(),
        transport: manifest.transport,
        installed,
        auth_ready,
        subscription_zero_token: manifest.subscription_zero_token || (auth_ready && oauth_backed),
        resolved_path: resolved_path.map(|p| p.to_string_lossy().into_owned()),
        priority: manifest.priority,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn builtin(id: &str) -> EngineManifest {
        EngineRegistry::builtin().get(id).unwrap().clone()
    }

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Scratch {
        fn new(tag: &str, files: &[&str]) -> Self {
            let root = env::temp_dir().join(format!("sf-engine-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            for relative in files {
                let path = root.join(relative);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, "{}").unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
                }
            }
            Self(root)
        }

        fn host(&self) -> HostEnv {
            HostEnv {
                home: Some(self.0.clone()),
                ..Default::default()
            }
        }
    }

    const AETHER: &str = if cfg!(windows) {
        ".local/bin/aether.exe"
    } else {
        ".local/bin/aether"
    };

    #[test]
    fn manifests_are_unique_and_demo_needs_no_installation() {
        let registry = EngineRegistry::builtin();
        let ids = registry
            .iter()
            .map(|m| m.id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(ids.len(), 10);
        assert_eq!(
            registry.get("aether").unwrap().transport,
            EngineTransport::AetherBridge
        );
        assert!(
            registry
                .iter()
                .all(|m| m.subscription_zero_token == (m.id != "aether"))
        );
        let statuses: Vec<_> = registry
            .iter()
            .map(|m| probe(m, &HostEnv::default()))
            .collect();
        assert_eq!(EngineProbe::auto_select(&statuses).unwrap().id, "demo");
        assert_eq!(
            registry.get("codex").unwrap().args,
            ["app-server", "-c", "notify=[]"]
        );
        assert!(
            registry
                .iter()
                .all(|m| (m.wire == WireDialect::Pi) == (m.id == "pi"))
        );
        assert_eq!(
            registry.get("claude-code").unwrap().args,
            [
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose"
            ]
        );
        assert_eq!(
            registry.get("vllm").unwrap().endpoint.as_deref(),
            Some("http://127.0.0.1:8000/v1/chat/completions")
        );
    }

    #[test]
    fn detection_only_needs_executable_and_any_hint() {
        let scratch = Scratch::new("detect", &["bin/codex", "bin/codex.exe"]);
        let mut m = builtin("codex");
        m.auth_hints = vec!["~/missing-test-path".into()];
        let host = HostEnv {
            paths: vec![scratch.0.join("bin")],
            ..scratch.host()
        };
        let missing = probe(&m, &host);
        assert!(missing.installed && !missing.auth_ready);
        m.auth_hints.push("~/.".into());
        let ready = probe(&m, &host);
        assert!(ready.auth_ready);
        let mut paid = ready.clone();
        paid.subscription_zero_token = false;
        paid.priority = 500;
        let demo = probe(&builtin("demo"), &HostEnv::default());
        assert_eq!(
            EngineProbe::auto_select(&[ready, paid, demo, missing])
                .unwrap()
                .id,
            "codex"
        );
        assert!(EngineProbe::auto_select(&[]).is_none());
    }

    #[test]
    fn aether_resolution_honors_each_override_in_order() {
        let name = if cfg!(windows) {
            "aether.exe"
        } else {
            "aether"
        };
        let file = |dir: &str| format!("{dir}/{name}");
        let files = [
            file("custom"),
            file("app/deps"),
            file("path"),
            AETHER.to_owned(),
        ];
        let scratch = Scratch::new("resolve", &files.each_ref().map(String::as_str));
        let aether = builtin("aether");
        let mut host = HostEnv {
            paths: vec![scratch.0.join("path")],
            exe_dir: Some(scratch.0.join("app/deps")),
            aether_bin: Some(scratch.0.join(&files[0])),
            ..scratch.host()
        };
        let found = |host: &HostEnv| {
            let resolved = resolve_binary(&aether, host);
            assert_eq!(
                probe(&aether, host).resolved_path,
                resolved.as_ref().map(|p| p.to_string_lossy().into_owned())
            );
            resolved
        };
        for expected in &files {
            assert_eq!(found(&host), Some(scratch.0.join(expected)));
            fs::remove_file(scratch.0.join(expected)).unwrap();
        }
        assert_eq!(found(&host), None);
        host.aether_bin = None;
        assert!(!probe(&aether, &host).installed);
    }

    #[cfg(windows)]
    #[test]
    fn windows_shims_resolve_by_extension() {
        for shim in ["pi.exe", "pi.cmd", "pi.bat"] {
            let scratch = Scratch::new("shim", &["pi", shim]);
            let host = HostEnv {
                paths: vec![scratch.0.clone()],
                ..Default::default()
            };
            assert_eq!(
                resolve_binary(&builtin("pi"), &host),
                Some(scratch.0.join(shim))
            );
        }
    }

    #[test]
    fn aether_manifest_lists_vault_and_oauth_session_hints() {
        let aether = builtin("aether");
        assert!(!aether.subscription_zero_token);
        for hint in [
            "~/Library/Application Support/aether/vault/vault.enc.json",
            "~/.local/share/aether/vault/vault.enc.json",
            "~/.codex/auth.json",
            "~/.claude/.credentials.json",
        ] {
            assert!(aether.auth_hints.iter().any(|h| h == hint), "{hint}");
        }
    }

    #[test]
    fn aether_oauth_requires_vault_and_oauth_marker() {
        let vault = AETHER_VAULT_PATHS[1];
        assert!(!aether_oauth_ready(None));
        let empty = Scratch::new("oauth-empty", &[]);
        assert!(!aether_oauth_ready(Some(&empty.0)));
        let vault_only = Scratch::new("oauth-vault", &[vault]);
        assert!(!aether_oauth_ready(Some(&vault_only.0)));
        let marker_only = Scratch::new("oauth-marker", &[".codex/auth.json"]);
        assert!(!aether_oauth_ready(Some(&marker_only.0)));
        for marker in AETHER_OAUTH_MARKERS {
            let home = Scratch::new("oauth-both", &[vault, marker]);
            assert!(aether_oauth_ready(Some(&home.0)), "{marker}");
        }
        let mac = Scratch::new(
            "oauth-mac",
            &[AETHER_VAULT_PATHS[0], ".claude/.credentials.json"],
        );
        assert!(aether_oauth_ready(Some(&mac.0)));
    }

    #[test]
    fn oauth_backed_aether_is_auto_selected_as_only_ready_engine() {
        let scratch = Scratch::new(
            "aether-oauth-select",
            &[AETHER, AETHER_VAULT_PATHS[1], ".codex/auth.json"],
        );
        let aether = builtin("aether");
        let status = probe(&aether, &scratch.host());
        assert!(status.installed && status.auth_ready && status.subscription_zero_token);
        let demo = probe(&builtin("demo"), &HostEnv::default());
        assert_eq!(
            EngineProbe::auto_select(&[demo, status]).unwrap().id,
            "aether"
        );
        let bare = Scratch::new("aether-forced", &[AETHER]);
        let forced = probe(
            &aether,
            &HostEnv {
                aether_oauth_forced: true,
                ..bare.host()
            },
        );
        assert!(forced.auth_ready && forced.subscription_zero_token);
    }

    #[test]
    fn api_key_only_aether_is_not_a_subscription_engine() {
        let scratch = Scratch::new("aether-api-key", &[AETHER, AETHER_VAULT_PATHS[1]]);
        let status = probe(&builtin("aether"), &scratch.host());
        assert!(status.installed && status.auth_ready);
        assert!(!status.subscription_zero_token);
        assert!(EngineProbe::auto_select(std::slice::from_ref(&status)).is_none());
        let missing = probe(&builtin("aether"), &HostEnv::default());
        assert!(!missing.installed && !missing.subscription_zero_token);
    }

    #[test]
    fn fast_mode_selects_only_ready_engines_and_owns_their_models() {
        let status = |id: &str, installed, auth_ready| EngineStatus {
            installed,
            auth_ready,
            ..probe(&builtin(id), &HostEnv::default())
        };
        let all = [
            status("aether", true, true),
            status("codex", true, true),
            status("claude-code", true, true),
        ];
        let pick = |engines: &[EngineStatus], recommended, preferred, fast| {
            let choice = select_engine(engines, recommended, preferred, fast);
            (choice.engine.map(str::to_owned), choice.model)
        };
        let chosen = |id: &str, model| (Some(id.to_owned()), model);
        let codex = Some("codex");
        assert_eq!(
            pick(&all, codex, None, true),
            chosen("aether", Some("gpt-6-luna"))
        );
        assert_eq!(
            pick(&all, codex, codex, true),
            chosen("codex", Some("gpt-6.2-sol"))
        );
        assert_eq!(
            pick(&all, codex, Some("claude-code"), true),
            chosen("claude-code", None)
        );
        assert_eq!(pick(&all, codex, codex, false), chosen("codex", None));
        assert_eq!(pick(&all, codex, None, false), (None, None));
        for (installed, auth_ready) in [(false, true), (true, false)] {
            let engines = [
                status("aether", installed, auth_ready),
                status("codex", true, true),
            ];
            assert_eq!(
                pick(&engines, codex, Some("aether"), true),
                chosen("codex", Some("gpt-6.2-sol"))
            );
            assert_eq!(pick(&engines[..1], codex, None, true), (None, None));
        }
        assert_eq!(
            pick(&all[2..], Some("claude-code"), None, true),
            (None, None)
        );
    }
}
