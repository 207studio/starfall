use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sf_protocol::{EngineStatus, EngineTransport};
use std::{
    env, fs,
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
    #[serde(default)]
    pub supports_steer: bool,
    pub model_flag: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EngineRegistry(Vec<EngineManifest>);

#[derive(Deserialize)]
struct ConstellationManifest {
    id: String,
    display_name: String,
    binary: String,
    transport: EngineTransport,
    #[serde(default)]
    args: Vec<String>,
    endpoint: Option<String>,
    model_flag: Option<String>,
    supports_steer: Option<bool>,
    subscription_zero_token: Option<bool>,
    priority: Option<u32>,
    auth_hints: Option<Vec<String>>,
    supports_image: Option<bool>,
    #[serde(rename = "default_mode")]
    _default_mode: Option<String>,
    #[serde(rename = "wire")]
    _wire: Option<String>,
    #[serde(rename = "resume_flag")]
    _resume_flag: Option<String>,
    #[serde(rename = "supports_multi_session")]
    _supports_multi_session: Option<bool>,
}

impl ConstellationManifest {
    fn into_manifest(self, defaults: &EngineRegistry) -> Option<EngineManifest> {
        let transport = self.transport;
        let builtin = defaults.get(&self.id);
        Some(EngineManifest {
            id: self.id,
            display_name: self.display_name,
            binary: self.binary,
            transport,
            args: self.args,
            endpoint: self.endpoint,
            model_flag: self.model_flag.or_else(|| builtin?.model_flag.clone()),
            supports_steer: self
                .supports_steer
                .unwrap_or_else(|| builtin.is_some_and(|m| m.supports_steer)),
            subscription_zero_token: !matches!(
                transport,
                EngineTransport::DirectHttp | EngineTransport::AetherBridge
            ) && self
                .subscription_zero_token
                .unwrap_or_else(|| builtin.is_some_and(|m| m.subscription_zero_token)),
            priority: self
                .priority
                .or_else(|| builtin.map(|m| m.priority))
                .unwrap_or_default(),
            auth_hints: self
                .auth_hints
                .or_else(|| builtin.map(|m| m.auth_hints.clone()))
                .unwrap_or_default(),
            supports_image: self
                .supports_image
                .unwrap_or_else(|| builtin.is_some_and(|m| m.supports_image)),
        })
    }
}

impl EngineRegistry {
    pub fn from_manifests(manifests: Vec<EngineManifest>) -> Self {
        Self(manifests)
    }

    pub fn from_constellation_toml_sources(sources: &[&str]) -> Result<Self> {
        let defaults = Self::builtin();
        let mut manifests = Vec::new();
        for (index, source) in sources.iter().enumerate() {
            let parsed: ConstellationManifest = toml::from_str(source)
                .with_context(|| format!("Invalid Constellation manifest #{}", index + 1))?;
            if let Some(manifest) = parsed.into_manifest(&defaults) {
                manifests.push(manifest);
            }
        }
        Ok(Self::from_manifests(manifests))
    }

    pub fn load_constellation_dir(dir: &Path) -> Result<Self> {
        let mut paths = Vec::new();
        for entry in fs::read_dir(dir).with_context(|| format!("Reading {}", dir.display()))? {
            let path = entry?.path();
            if path.extension().is_some_and(|ext| ext == "toml") && path.is_file() {
                paths.push(path);
            }
        }
        paths.sort();
        let sources = paths
            .iter()
            .map(|path| {
                fs::read_to_string(path).with_context(|| format!("Reading {}", path.display()))
            })
            .collect::<Result<Vec<_>>>()?;
        Self::from_constellation_toml_sources(
            &sources.iter().map(String::as_str).collect::<Vec<_>>(),
        )
    }

    pub fn subscription_only(&self) -> Self {
        Self::from_manifests(
            self.iter()
                .filter(|m| m.subscription_zero_token && m.transport != EngineTransport::DirectHttp)
                .cloned()
                .collect(),
        )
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
        let paths = env::var_os("PATH")
            .map(|p| env::split_paths(&p).collect::<Vec<_>>())
            .unwrap_or_default();
        let home = env::home_dir();
        self.iter()
            .map(|m| probe(m, &paths, home.as_deref()))
            .collect()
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

pub(crate) fn resolve_aether_binary() -> Option<PathBuf> {
    if let Some(custom) = env::var_os("CONSTELLATION_AETHER_BIN").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(custom);
        if executable(&p) {
            return Some(p);
        }
    }
    let bin_name = if cfg!(windows) {
        "aether.exe"
    } else {
        "aether"
    };
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(bin_name);
            if executable(&sibling) {
                return Some(sibling);
            }
            if let Some(parent) = dir.parent() {
                let parent_sibling = parent.join(bin_name);
                if executable(&parent_sibling) {
                    return Some(parent_sibling);
                }
            }
        }
    }
    let path_hit = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(&bin_name))
        .find(|p| executable(p));
    if path_hit.is_some() {
        return path_hit;
    }
    env::home_dir()
        .map(|home| home.join(".local").join("bin").join(bin_name))
        .filter(|p| executable(p))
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

fn aether_oauth_forced() -> bool {
    env::var_os("AETHER_OAUTH_READY").is_some_and(|value| value == "1")
}

fn probe(manifest: &EngineManifest, paths: &[PathBuf], home: Option<&Path>) -> EngineStatus {
    let oauth = manifest.transport == EngineTransport::AetherBridge
        && (aether_oauth_forced() || aether_oauth_ready(home));
    probe_with_oauth(manifest, paths, home, oauth)
}

pub(crate) fn probe_with_oauth(
    manifest: &EngineManifest,
    paths: &[PathBuf],
    home: Option<&Path>,
    oauth_ready: bool,
) -> EngineStatus {
    let builtin = manifest.transport == EngineTransport::BuiltinDemo;
    let resolved_path = if builtin {
        None
    } else if manifest.transport == EngineTransport::AetherBridge && manifest.binary == "aether" {
        resolve_aether_binary()
    } else {
        paths
            .iter()
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(|dir| dir.join(&manifest.binary))
            .find_map(|p| {
                #[cfg(windows)]
                for ext in ["exe", "cmd", "bat"] {
                    let path = p.with_extension(ext);
                    if executable(&path) {
                        return Some(path);
                    }
                }
                executable(&p).then_some(p)
            })
    };
    let installed = builtin || resolved_path.is_some();
    let oauth_backed = oauth_ready && manifest.transport == EngineTransport::AetherBridge;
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

    #[test]
    fn constellation_sources_keep_native_arguments_and_enrich_known_engines() -> Result<()> {
        let registry = EngineRegistry::from_constellation_toml_sources(&[
            r#"id = "codex"
display_name = "Local Codex"
binary = "local-codex"
transport = "json_rpc"
args = ["app-server", "--local"]
default_mode = "native"
wire = "codex"
supports_steer = true
supports_multi_session = true"#,
            r#"id = "unknown"
display_name = "Unknown"
binary = "unknown"
transport = "stream_json"
resume_flag = "--resume"
model_flag = "--model""#,
            r#"id = "aether-harness"
display_name = "Aether Harness"
binary = "aether"
transport = "aether_bridge""#,
            r#"id = "ollama"
display_name = "Ollama"
binary = "ollama"
transport = "direct_http"
subscription_zero_token = true
endpoint = "http://localhost:11434/v1/chat/completions""#,
            r#"id = "gemini"
display_name = "Gemini"
binary = "gemini"
transport = "stream_json"
subscription_zero_token = false"#,
        ])?;
        let codex = registry.get("codex").unwrap();
        assert_eq!(codex.binary, "local-codex");
        assert_eq!(codex.args, ["app-server", "--local"]);
        assert_eq!(codex.priority, 100);
        assert!(codex.supports_image && codex.supports_steer);
        assert!(
            codex
                .auth_hints
                .iter()
                .any(|hint| hint == "~/.codex/auth.json")
        );
        assert_eq!(
            registry.get("unknown").unwrap().model_flag.as_deref(),
            Some("--model")
        );
        assert_eq!(
            registry.get("aether-harness").unwrap().transport,
            EngineTransport::AetherBridge
        );
        assert_eq!(
            registry.get("ollama").unwrap().transport,
            EngineTransport::DirectHttp
        );
        let subscriptions = registry.subscription_only();
        assert_eq!(
            subscriptions
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["codex"]
        );
        let builtins = EngineRegistry::builtin();
        let custom = EngineRegistry::from_manifests(vec![
            builtins.get("ollama").unwrap().clone(),
            codex.clone(),
        ]);
        assert_eq!(custom.subscription_only().iter().count(), 1);
        assert!(EngineRegistry::from_constellation_toml_sources(&["id = 1"]).is_err());
        let invalid = r#"id = "pi"
display_name = "Pi"
binary = "pi"
transport = "json_rpc"
wire = "pi"
supports_multi_session = "yes""#;
        assert!(EngineRegistry::from_constellation_toml_sources(&[invalid]).is_err());
        Ok(())
    }

    #[test]
    fn constellation_directory_loads_real_manifests_when_available() -> Result<()> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../constellation-v2/crates/cst-exec/engines");
        if !dir.try_exists()? {
            return Ok(());
        }
        let registry = EngineRegistry::load_constellation_dir(&dir)?;
        assert_eq!(registry.get("codex").unwrap().args, ["app-server"]);
        assert_eq!(
            registry.get("gemini").unwrap().transport,
            EngineTransport::StreamJson
        );
        assert_eq!(
            registry.get("pi").unwrap().model_flag.as_deref(),
            Some("--model")
        );
        assert!(registry.get("ollama").unwrap().endpoint.is_some());
        let subscriptions = registry.subscription_only();
        for id in [
            "codex",
            "claude-code",
            "gemini",
            "antigravity",
            "pi",
            "opencode",
        ] {
            assert!(subscriptions.get(id).is_some(), "{id}");
        }
        for id in ["aider", "aether-harness", "ollama", "vllm"] {
            assert!(subscriptions.get(id).is_none(), "{id}");
        }
        Ok(())
    }

    #[test]
    fn manifests_are_unique_and_demo_needs_no_installation() {
        let registry = EngineRegistry::builtin();
        let ids = registry
            .iter()
            .map(|m| m.id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(ids.len(), 10);
        assert!(registry.get("aether").is_some());
        assert_eq!(
            registry.get("aether").unwrap().transport,
            EngineTransport::AetherBridge
        );
        assert!(
            registry
                .iter()
                .filter(|m| m.id != "aether")
                .all(|m| m.subscription_zero_token)
        );
        let statuses: Vec<_> = registry.iter().map(|m| probe(m, &[], None)).collect();
        assert_eq!(EngineProbe::auto_select(&statuses).unwrap().id, "demo");
        assert!(registry.get("codex").unwrap().supports_steer);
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
        let registry = EngineRegistry::builtin();
        let mut m = registry.get("codex").unwrap().clone();
        let exe = env::current_exe().unwrap();
        let dir = exe.parent().unwrap();
        m.binary = exe.file_name().unwrap().to_string_lossy().into_owned();
        m.auth_hints = vec!["~/missing-test-path".into()];
        let paths = [dir.to_owned()];
        let missing = probe(&m, &paths, Some(dir));
        assert!(missing.installed && !missing.auth_ready);
        m.auth_hints.push("~/.".into());
        let ready = probe(&m, &paths, Some(dir));
        assert!(ready.auth_ready);
        let mut paid = ready.clone();
        paid.subscription_zero_token = false;
        paid.priority = 500;
        let demo = probe(registry.get("demo").unwrap(), &[], None);
        assert_eq!(
            EngineProbe::auto_select(&[ready, paid, demo, missing])
                .unwrap()
                .id,
            "codex"
        );
        assert!(EngineProbe::auto_select(&[]).is_none());
    }

    fn scratch_home(tag: &str, files: &[&str]) -> PathBuf {
        let home = env::temp_dir().join(format!("sf-engine-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        for relative in files {
            let path = home.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "{}").unwrap();
        }
        fs::create_dir_all(&home).unwrap();
        home
    }

    fn local_aether() -> (EngineManifest, Vec<PathBuf>) {
        let mut manifest = EngineRegistry::builtin().get("aether").unwrap().clone();
        let exe = env::current_exe().unwrap();
        manifest.binary = exe.file_name().unwrap().to_string_lossy().into_owned();
        (manifest, vec![exe.parent().unwrap().to_owned()])
    }

    #[test]
    fn aether_manifest_lists_vault_and_oauth_session_hints() {
        let registry = EngineRegistry::builtin();
        let aether = registry.get("aether").unwrap();
        assert!(!aether.subscription_zero_token);
        for hint in [
            "~/Library/Application Support/aether/vault/vault.enc.json",
            "~/.local/share/aether/vault/vault.enc.json",
            "~/.codex/auth.json",
            "~/.claude/.credentials.json",
        ] {
            assert!(aether.auth_hints.iter().any(|h| h == hint), "{hint}");
        }
        assert!(registry.subscription_only().get("aether").is_none());
    }

    #[test]
    fn aether_oauth_requires_vault_and_oauth_marker() {
        let vault = AETHER_VAULT_PATHS[1];
        assert!(!aether_oauth_ready(None));
        let empty = scratch_home("oauth-empty", &[]);
        assert!(!aether_oauth_ready(Some(&empty)));
        let vault_only = scratch_home("oauth-vault", &[vault]);
        assert!(!aether_oauth_ready(Some(&vault_only)));
        let marker_only = scratch_home("oauth-marker", &[".codex/auth.json"]);
        assert!(!aether_oauth_ready(Some(&marker_only)));
        for marker in AETHER_OAUTH_MARKERS {
            let home = scratch_home("oauth-both", &[vault, marker]);
            assert!(aether_oauth_ready(Some(&home)), "{marker}");
            let _ = fs::remove_dir_all(home);
        }
        let mac = scratch_home(
            "oauth-mac",
            &[AETHER_VAULT_PATHS[0], ".claude/.credentials.json"],
        );
        assert!(aether_oauth_ready(Some(&mac)));
        for home in [empty, vault_only, marker_only, mac] {
            let _ = fs::remove_dir_all(home);
        }
    }

    #[test]
    fn oauth_backed_aether_is_auto_selected_as_only_ready_engine() {
        let (manifest, paths) = local_aether();
        let home = scratch_home(
            "aether-oauth-select",
            &[AETHER_VAULT_PATHS[1], ".codex/auth.json"],
        );
        let oauth = aether_oauth_ready(Some(&home));
        let status = probe_with_oauth(&manifest, &paths, Some(&home), oauth);
        assert!(status.installed && status.auth_ready && status.subscription_zero_token);
        assert!(!manifest.subscription_zero_token);
        let demo = probe(EngineRegistry::builtin().get("demo").unwrap(), &[], None);
        let statuses = [demo, status];
        assert_eq!(EngineProbe::auto_select(&statuses).unwrap().id, "aether");
        let forced = probe_with_oauth(&manifest, &paths, None, true);
        assert!(forced.auth_ready && forced.subscription_zero_token);
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn api_key_only_aether_is_not_a_subscription_engine() {
        let (manifest, paths) = local_aether();
        let home = scratch_home("aether-api-key", &[AETHER_VAULT_PATHS[1]]);
        let oauth = aether_oauth_ready(Some(&home));
        assert!(!oauth);
        let status = probe_with_oauth(&manifest, &paths, Some(&home), oauth);
        assert!(status.installed && status.auth_ready);
        assert!(!status.subscription_zero_token);
        assert!(EngineProbe::auto_select(std::slice::from_ref(&status)).is_none());
        let mut codex = EngineRegistry::builtin().get("codex").unwrap().clone();
        codex.binary = manifest.binary.clone();
        let codex_status = probe_with_oauth(&codex, &paths, Some(&home), true);
        assert!(!codex_status.auth_ready);
        let missing = probe_with_oauth(
            EngineRegistry::builtin().get("aether").unwrap(),
            &[],
            None,
            false,
        );
        assert!(!missing.subscription_zero_token);
        let _ = fs::remove_dir_all(home);
    }
}
