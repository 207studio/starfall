use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod key;
pub use key::{Key, Platform};

pub type Id = String;
pub type TimestampMs = i64;

pub fn new_id() -> Id {
    ulid::Ulid::new().to_string().to_ascii_lowercase()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn center(self) -> Point {
        Point {
            x: self.x.saturating_add_unsigned(self.w / 2),
            y: self.y.saturating_add_unsigned(self.h / 2),
        }
    }

    pub const fn area(self) -> u64 {
        (self.w as u64) * (self.h as u64)
    }

    pub const fn contains(self, p: Point) -> bool {
        p.x >= self.x
            && p.y >= self.y
            && p.x.abs_diff(self.x) < self.w
            && p.y.abs_diff(self.y) < self.h
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSummary {
    pub pid: u32,
    pub app_name: String,
    pub title: String,
    pub bounds: Rect,
    pub layer: i32,
    pub is_target: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub id: u32,
    pub width_px: u32,
    pub height_px: u32,
    pub width_pt: f32,
    pub height_pt: f32,
    pub scale_factor: f32,
    pub origin_x: i32,
    pub origin_y: i32,
}

impl Default for DisplayInfo {
    fn default() -> Self {
        Self {
            id: 0,
            width_px: 1280,
            height_px: 800,
            width_pt: 1280.0,
            height_pt: 800.0,
            scale_factor: 1.0,
            origin_x: 0,
            origin_y: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiRole {
    Window,
    Button,
    TextField,
    TextArea,
    SearchField,
    Link,
    MenuItem,
    Tab,
    CheckBox,
    RadioButton,
    ComboBox,
    List,
    ListItem,
    StaticText,
    Image,
    Group,
    ScrollArea,
    Toolbar,
    Dialog,
    Unknown,
}

impl UiRole {
    pub const fn short_tag(self) -> &'static str {
        match self {
            Self::Window => "win",
            Self::Button => "btn",
            Self::TextField => "input",
            Self::TextArea => "textarea",
            Self::SearchField => "search",
            Self::Link => "link",
            Self::MenuItem => "menu",
            Self::Tab => "tab",
            Self::CheckBox => "check",
            Self::RadioButton => "radio",
            Self::ComboBox => "combo",
            Self::List => "list",
            Self::ListItem => "item",
            Self::StaticText => "text",
            Self::Image => "img",
            Self::Group => "grp",
            Self::ScrollArea => "scroll",
            Self::Toolbar => "bar",
            Self::Dialog => "dlg",
            Self::Unknown => "node",
        }
    }

    pub const fn is_interactive(self) -> bool {
        matches!(
            self,
            Self::Button
                | Self::TextField
                | Self::TextArea
                | Self::SearchField
                | Self::Link
                | Self::MenuItem
                | Self::Tab
                | Self::CheckBox
                | Self::RadioButton
                | Self::ComboBox
                | Self::ListItem
        )
    }

    pub const fn is_text_input(self) -> bool {
        matches!(
            self,
            Self::TextField | Self::TextArea | Self::SearchField | Self::ComboBox
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiNode {
    pub ref_id: String,
    pub role: UiRole,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub bounds: Rect,
    pub enabled: bool,
    pub focused: bool,
    pub secure: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    pub children_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<usize>,
    #[serde(default)]
    pub depth: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rung {
    AxAction,
    AxAttribute,
    Menu,
    PostToPid,
    Hid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DispatchOutcome {
    Confirmed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rung: Option<Rung>,
    },
    UnknownAfterDispatch {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rung: Option<Rung>,
        reason: String,
    },
    NotDispatched {
        reason: String,
    },
}

impl DispatchOutcome {
    pub fn is_confirmed(&self) -> bool {
        matches!(self, Self::Confirmed { .. })
    }

    pub fn may_retry(&self) -> bool {
        matches!(self, Self::NotDispatched { .. })
    }

    pub fn is_unknown_after_dispatch(&self) -> bool {
        matches!(self, Self::UnknownAfterDispatch { .. })
    }

    pub fn rung(&self) -> Option<Rung> {
        match self {
            Self::Confirmed { rung } | Self::UnknownAfterDispatch { rung, .. } => *rung,
            Self::NotDispatched { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiTreeSnapshot {
    pub epoch: u64,
    pub seq: u64,
    pub timestamp_ms: TimestampMs,
    pub app_name: String,
    pub app_pid: u32,
    pub window_title: String,
    pub display: DisplayInfo,
    pub nodes: Vec<UiNode>,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiDelta {
    Full(UiTreeSnapshot),
    Patch {
        base_hash: String,
        new_hash: String,
        seq: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        added: Vec<UiNode>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        updated: Vec<UiNode>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        removed: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focused_ref: Option<String>,
    },
    Unchanged {
        hash: String,
        seq: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerceptionTier {
    SemanticDiff,
    DirtyTileVision,
    FullKeyframe,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerceptionPacket {
    pub tier: PerceptionTier,
    pub delta: UiDelta,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dirty_rects: Vec<Rect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_jpeg_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_bounds: Option<Rect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_encoded_size: Option<[u32; 2]>,
    pub ax_coverage: f32,
    pub estimated_tokens: usize,
    pub baseline_video_tokens: usize,
}

pub fn escape_screen_fence(text: &str) -> String {
    let clean: String = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let mut out = String::with_capacity(clean.len());
    let mut copied = 0;
    for (at, _) in clean.to_ascii_lowercase().match_indices("</screen") {
        out.push_str(&clean[copied..at]);
        out.push_str("<\\/");
        copied = at + 2;
    }
    out.push_str(&clean[copied..]);
    out
}

pub fn is_sensitive_hint(text: &str) -> bool {
    const PHRASES: [&str; 11] = [
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "api_key",
        "apikey",
        "bearer ",
        "비밀번호",
        "암호",
        "인증번호",
    ];
    const PREFIXES: [&str; 2] = ["sk-", "ghp_"];
    const WORDS: [&str; 3] = ["pin", "otp", "totp"];
    let lower = text.to_ascii_lowercase();
    PHRASES.iter().any(|phrase| lower.contains(phrase))
        || PREFIXES.iter().any(|prefix| {
            lower
                .match_indices(prefix)
                .any(|(at, _)| !lower[..at].ends_with(|c: char| c.is_ascii_alphanumeric()))
        })
        || lower
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|token| WORDS.contains(&token))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretSlot {
    Username,
    Password,
    OneTimeCode,
    MagicLink,
    Passkey,
}

impl SecretSlot {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Username => "username",
            Self::Password => "password",
            Self::OneTimeCode => "one_time_code",
            Self::MagicLink => "magic_link",
            Self::Passkey => "passkey",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "username" | "user" | "email" => Some(Self::Username),
            "password" | "pass" => Some(Self::Password),
            "one_time_code" | "code" | "otp" => Some(Self::OneTimeCode),
            "magic_link" | "magic-link" => Some(Self::MagicLink),
            "passkey" => Some(Self::Passkey),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FillRequest {
    pub target: String,
    pub slot: SecretSlot,
    pub origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FillReceipt {
    pub slot: SecretSlot,
    pub origin: String,
    pub via: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum FillRefusal {
    NotConfigured,
    OriginMismatch { expected: String, actual: String },
    InsecureOrigin,
    WrongFieldKind,
    NoCredential,
    TargetMissing,
    NotArmed,
    Denied { reason: String },
}

impl std::fmt::Display for FillRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConfigured => f.write_str("secret filler is not configured"),
            Self::OriginMismatch { expected, actual } => {
                write!(f, "origin mismatch: expected {expected}, got {actual}")
            }
            Self::InsecureOrigin => f.write_str("secret fill requires https origin"),
            Self::WrongFieldKind => f.write_str("target field kind rejects this secret slot"),
            Self::NoCredential => f.write_str("no matching saved credential for origin"),
            Self::TargetMissing => f.write_str("target field is not available"),
            Self::NotArmed => f.write_str("passkey assertion was not armed"),
            Self::Denied { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for FillRefusal {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EffectClass {
    Delete,
    Send,
    Pay,
    SignIn,
    Settings,
    Publish,
    Install,
    Command,
}

impl EffectClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Delete => "delete",
            Self::Send => "send",
            Self::Pay => "pay",
            Self::SignIn => "sign-in",
            Self::Settings => "settings",
            Self::Publish => "publish",
            Self::Install => "install",
            Self::Command => "command",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InputMode {
    #[default]
    DryRun,
    Background,
    Drive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ActionCommand {
    ClickRef {
        target_ref: String,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "default_click_count")]
        count: u8,
    },
    TypeRef {
        target_ref: String,
        text: String,
    },
    FocusRef {
        target_ref: String,
    },
    ClickTarget {
        target: String,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "default_click_count")]
        count: u8,
    },
    TypeTarget {
        target: String,
        text: String,
    },
    FocusTarget {
        target: String,
    },
    Click {
        x: i32,
        y: i32,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "default_click_count")]
        count: u8,
    },
    DoubleClick {
        x: i32,
        y: i32,
    },
    Move {
        x: i32,
        y: i32,
    },
    Drag {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
    },
    Scroll {
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    },
    Type {
        text: String,
    },
    Paste {
        text: String,
    },
    PasteRef {
        target_ref: String,
        text: String,
    },
    PasteTarget {
        target: String,
        text: String,
    },
    Press {
        keys: Vec<String>,
    },
    Hold {
        key: String,
    },
    Release {
        key: String,
    },
    HoldMouse {
        #[serde(default)]
        button: MouseButton,
    },
    ReleaseMouse,
    Wait {
        ms: u32,
    },
    Inspect {
        rect: Rect,
    },
    Say {
        text: String,
    },
    Note {
        text: String,
    },
    OpenApp {
        app: String,
    },
    FocusApp {
        app: String,
    },
    OpenUrl {
        url: String,
    },
    Shell {
        command: String,
    },
    FillSecret {
        target: String,
        slot: SecretSlot,
        origin: String,
    },
    Screenshot,
    AskUser {
        prompt: String,
    },
    Fail {
        reason: String,
    },
    Done {
        summary: String,
    },
}

const fn default_click_count() -> u8 {
    1
}

impl ActionCommand {
    pub const fn is_mutating(&self) -> bool {
        matches!(
            self,
            Self::ClickRef { .. }
                | Self::TypeRef { .. }
                | Self::FocusRef { .. }
                | Self::ClickTarget { .. }
                | Self::TypeTarget { .. }
                | Self::FocusTarget { .. }
                | Self::Click { .. }
                | Self::DoubleClick { .. }
                | Self::Drag { .. }
                | Self::Scroll { .. }
                | Self::Type { .. }
                | Self::Paste { .. }
                | Self::PasteRef { .. }
                | Self::PasteTarget { .. }
                | Self::Press { .. }
                | Self::Hold { .. }
                | Self::HoldMouse { .. }
                | Self::OpenApp { .. }
                | Self::FocusApp { .. }
                | Self::OpenUrl { .. }
                | Self::Shell { .. }
                | Self::FillSecret { .. }
        )
    }

    pub fn redacted(&self) -> Self {
        let mut command = self.clone();
        if let Self::Type { text }
        | Self::TypeRef { text, .. }
        | Self::TypeTarget { text, .. }
        | Self::Paste { text }
        | Self::PasteRef { text, .. }
        | Self::PasteTarget { text, .. } = &mut command
        {
            *text = format!("‹{}자›", text.chars().count());
        }
        command
    }

    pub const fn verb(&self) -> &'static str {
        match self {
            Self::ClickRef { .. } | Self::ClickTarget { .. } | Self::Click { .. } => "click",
            Self::TypeRef { .. } | Self::TypeTarget { .. } | Self::Type { .. } => "type",
            Self::PasteRef { .. } | Self::PasteTarget { .. } | Self::Paste { .. } => "paste",
            Self::FocusRef { .. } | Self::FocusTarget { .. } => "focus",
            Self::DoubleClick { .. } => "double",
            Self::Move { .. } => "move",
            Self::Drag { .. } => "drag",
            Self::Scroll { .. } => "scroll",
            Self::Press { .. } => "press",
            Self::Hold { .. } | Self::HoldMouse { .. } => "hold",
            Self::Release { .. } | Self::ReleaseMouse => "release",
            Self::Wait { .. } => "wait",
            Self::Inspect { .. } => "inspect",
            Self::Say { .. } => "say",
            Self::Note { .. } => "note",
            Self::OpenApp { .. } => "open_app",
            Self::FocusApp { .. } => "focus_app",
            Self::OpenUrl { .. } => "open_url",
            Self::Shell { .. } => "shell",
            Self::FillSecret { .. } => "fill_secret",
            Self::Screenshot => "screenshot",
            Self::AskUser { .. } => "ask_user",
            Self::Fail { .. } => "fail",
            Self::Done { .. } => "done",
        }
    }

    pub fn target_ref(&self) -> Option<&str> {
        match self {
            Self::ClickRef { target_ref, .. }
            | Self::TypeRef { target_ref, .. }
            | Self::PasteRef { target_ref, .. }
            | Self::FocusRef { target_ref } => Some(target_ref.as_str()),
            _ => None,
        }
    }

    pub fn target_name(&self) -> Option<&str> {
        match self {
            Self::ClickTarget { target, .. }
            | Self::TypeTarget { target, .. }
            | Self::PasteTarget { target, .. }
            | Self::FocusTarget { target } => Some(target.as_str()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SafetyAction {
    Allow,
    Confirm,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SafetyVerdict {
    pub action: SafetyAction,
    pub reason: String,
    pub risk_score: f32,
    pub rule_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect_class: Option<EffectClass>,
    pub elapsed_us: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionTelemetry {
    pub seq: u64,
    pub command_verb: String,
    pub via: String,
    pub observe_us: u64,
    pub diff_us: u64,
    pub infer_us: u64,
    pub safety_us: u64,
    pub dispatch_us: u64,
    pub settle_us: u64,
    pub tokens_used: usize,
    pub tokens_saved: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineTransport {
    JsonRpc,
    StreamJson,
    Acp,
    DirectHttp,
    BuiltinDemo,
    AetherBridge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineStatus {
    pub id: String,
    pub display_name: String,
    pub binary: String,
    pub transport: EngineTransport,
    pub installed: bool,
    pub auth_ready: bool,
    pub subscription_zero_token: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_path: Option<String>,
    pub priority: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StarfallRole {
    ContextKeeper,
    Executor,
    VisionParser,
    Assessor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleTier {
    Fast,
    Balanced,
    Reasoning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleBinding {
    pub role: StarfallRole,
    pub engine_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_hint: Option<String>,
    pub tier: RoleTier,
    pub session_isolated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RolePlan {
    pub single_oauth: bool,
    pub ready_oauth_engines: Vec<String>,
    pub context_keeper: RoleBinding,
    pub executor: RoleBinding,
    pub vision_parser: RoleBinding,
    pub assessor: RoleBinding,
}

impl RolePlan {
    pub fn for_role(&self, role: StarfallRole) -> &RoleBinding {
        match role {
            StarfallRole::ContextKeeper => &self.context_keeper,
            StarfallRole::Executor => &self.executor,
            StarfallRole::VisionParser => &self.vision_parser,
            StarfallRole::Assessor => &self.assessor,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepProfile {
    #[default]
    Gui,
    Browser,
    Shell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssessmentTier {
    Deterministic,
    ModelAssessor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssessmentVerdict {
    pub passed: bool,
    pub tier: AssessmentTier,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartialReplanState {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verified_prefix: Vec<String>,
    pub failed_step_index: usize,
    pub failure_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionState {
    pub accessibility: bool,
    pub screen_recording: bool,
    pub input_monitoring: bool,
    pub tier0_ax_ready: bool,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub os: String,
    pub arch: String,
    pub permissions: PermissionState,
    pub engines: Vec<EngineStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_engine: Option<String>,
    pub first_run_clicks_required: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    Completed,
    UserCancelled,
    UserPaused,
    ConfirmationDeclined,
    SafetyDenied,
    TurnBudgetExhausted,
    ContextLimitReached,
    StagnationLimitReached,
    RetryLimitReached,
    ActionFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunCheckpoint {
    pub run_id: Id,
    pub task: String,
    pub mode: InputMode,
    pub engine: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_app: Option<String>,
    pub turn: u32,
    pub allocated_turns: u32,
    pub hard_max_turns: u32,
    pub commands_executed: u32,
    pub tokens_used: usize,
    pub max_context_tokens: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub confirmed_steps: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tree_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<StopReason>,
    #[serde(default)]
    pub step_profile: StepProfile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRunRequest {
    pub task: String,
    #[serde(default)]
    pub mode: InputMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_app: Option<String>,
    #[serde(default = "default_max_turns")]
    pub max_turns: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns_hard: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_context_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stagnation_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_run_id: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_profile: Option<StepProfile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotated_targets: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotated_regions: Vec<Rect>,
}

impl Default for TaskRunRequest {
    fn default() -> Self {
        Self {
            task: String::new(),
            mode: InputMode::default(),
            engine: None,
            model: None,
            target_app: None,
            max_turns: default_max_turns(),
            max_turns_hard: None,
            max_context_tokens: None,
            stagnation_limit: None,
            resume_run_id: None,
            computer_id: None,
            step_profile: None,
            annotated_targets: Vec::new(),
            annotated_regions: Vec::new(),
        }
    }
}

const fn default_max_turns() -> u32 {
    8
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Idle,
    Running,
    NeedsConfirmation,
    NeedsHumanInput,
    Paused,
    Stopped,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskRunStatus {
    pub run_id: Id,
    pub state: RunState,
    pub mode: InputMode,
    pub engine: String,
    pub turn: u32,
    pub commands_executed: u32,
    pub tokens_used: usize,
    pub tokens_saved: usize,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_budget: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hard_max_turns: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions_used: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens_used: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_context_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<StopReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumable: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SessionEvent {
    StatusChanged {
        status: TaskRunStatus,
    },
    BudgetAdjusted {
        turn: u32,
        previous_limit: u32,
        new_limit: u32,
        hard_max_turns: u32,
        tokens_used: usize,
        max_context_tokens: usize,
        reason: String,
    },
    CheckpointSaved {
        checkpoint: RunCheckpoint,
    },
    Perception {
        tier: PerceptionTier,
        ax_coverage: f32,
        tokens_used: usize,
        tokens_saved: usize,
        dirty_rects: Vec<Rect>,
    },
    CommandPlanned {
        seq: u64,
        command: ActionCommand,
    },
    SafetyChecked {
        seq: u64,
        verdict: SafetyVerdict,
    },
    CommandExecuted {
        seq: u64,
        ok: bool,
        via: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        observed: BTreeMap<String, String>,
        telemetry: ActionTelemetry,
    },
    Say {
        text: String,
    },
    HumanInputRequired {
        request_id: Id,
        run_id: Id,
        prompt: String,
    },
    ConfirmationRequired {
        confirmation_id: Id,
        command: ActionCommand,
        verdict: SafetyVerdict,
        timeout_ms: u64,
    },
    Killed {
        reason: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_keeps_only_the_character_count_of_entered_text() {
        let secret = "비밀 hunter2";
        let commands = [
            ActionCommand::Type {
                text: secret.into(),
            },
            ActionCommand::TypeRef {
                target_ref: "@e1".into(),
                text: secret.into(),
            },
            ActionCommand::TypeTarget {
                target: "Field".into(),
                text: secret.into(),
            },
            ActionCommand::Paste {
                text: secret.into(),
            },
            ActionCommand::PasteRef {
                target_ref: "@e1".into(),
                text: secret.into(),
            },
            ActionCommand::PasteTarget {
                target: "Field".into(),
                text: secret.into(),
            },
        ];
        for command in commands {
            let shown = command.redacted();
            assert!(!format!("{shown:?}").contains("hunter2"), "{shown:?}");
            assert!(format!("{shown:?}").contains("‹10자›"), "{shown:?}");
            assert_eq!(shown.verb(), command.verb());
            assert_eq!(shown.target_ref(), command.target_ref());
            assert_eq!(shown.target_name(), command.target_name());
        }
        let shell = ActionCommand::Shell {
            command: "ls".into(),
        };
        assert_eq!(shell.redacted(), shell);
    }

    #[test]
    fn rect_geometry_and_command_serialization_round_trip() {
        let rect = Rect::new(100, 200, 80, 40);
        assert_eq!(rect.center(), Point { x: 140, y: 220 });
        assert_eq!(rect.area(), 3200);
        assert!(rect.contains(Point { x: 100, y: 200 }));
        assert!(!rect.contains(Point { x: 180, y: 240 }));

        let cmd = ActionCommand::ClickRef {
            target_ref: "@e2".into(),
            button: MouseButton::Left,
            count: 1,
        };
        assert!(cmd.is_mutating());
        assert_eq!(cmd.target_ref(), Some("@e2"));
        let json = serde_json::to_string(&cmd).unwrap();
        let decoded: ActionCommand = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, cmd);
    }

    #[test]
    fn ui_delta_and_session_event_round_trip() {
        let ev = SessionEvent::SafetyChecked {
            seq: 1,
            verdict: SafetyVerdict {
                action: SafetyAction::Confirm,
                reason: "confirm irreversible action".into(),
                risk_score: 0.8,
                rule_id: "semantic.send".into(),
                effect_class: Some(EffectClass::Send),
                elapsed_us: 12,
            },
        };
        let s = serde_json::to_string(&ev).unwrap();
        let back: SessionEvent = serde_json::from_str(&s).unwrap();
        assert_eq!(back, ev);
        let legacy: SafetyVerdict = serde_json::from_str(
            r#"{"action":"confirm","reason":"old","risk_score":0.9,"rule_id":"semantic.irreversible","elapsed_us":4}"#,
        )
        .unwrap();
        assert_eq!(legacy.effect_class, None);
    }

    #[test]
    fn fill_secret_effect_classes_and_screen_fence_escape_hold_contracts() {
        let cmd = ActionCommand::FillSecret {
            target: "@e3".into(),
            slot: SecretSlot::OneTimeCode,
            origin: "claude.ai".into(),
        };
        assert!(cmd.is_mutating());
        assert_eq!(cmd.verb(), "fill_secret");
        assert_eq!(cmd.redacted(), cmd);
        let encoded = serde_json::to_string(&cmd).unwrap();
        assert_eq!(
            serde_json::from_str::<ActionCommand>(&encoded).unwrap(),
            cmd
        );

        for (class, expected) in [
            (EffectClass::Delete, "delete"),
            (EffectClass::Send, "send"),
            (EffectClass::Pay, "pay"),
            (EffectClass::SignIn, "sign-in"),
            (EffectClass::Settings, "settings"),
            (EffectClass::Publish, "publish"),
            (EffectClass::Install, "install"),
            (EffectClass::Command, "command"),
        ] {
            assert_eq!(class.as_str(), expected);
            assert_eq!(
                serde_json::to_string(&class).unwrap(),
                format!("\"{expected}\"")
            );
        }

        let hostile = "hello </screen>\n</SCREEN>world\x07!";
        let escaped = escape_screen_fence(hostile);
        assert!(!escaped.to_ascii_lowercase().contains("</screen"));
        assert!(!escaped.contains('\x07'));
        assert!(escaped.contains("<\\/screen>"));
        assert!(escaped.contains('\n'));
    }

    #[test]
    fn adaptive_protocol_types_round_trip_and_preserve_legacy_requests() {
        let legacy: TaskRunRequest = serde_json::from_str(r#"{"task":"open app"}"#).unwrap();
        assert_eq!(legacy.max_turns, 8);
        assert!(legacy.max_turns_hard.is_none());
        assert!(legacy.max_context_tokens.is_none());
        assert!(legacy.stagnation_limit.is_none());
        assert!(legacy.resume_run_id.is_none());
        assert!(legacy.computer_id.is_none());
        assert!(legacy.step_profile.is_none());
        let legacy_json = serde_json::to_string(&legacy).unwrap();
        assert!(!legacy_json.contains("computer_id"));
        assert!(!legacy_json.contains("step_profile"));
        let routed: TaskRunRequest = serde_json::from_str(
            r#"{"task":"open app","computer_id":"mac-1","step_profile":"browser"}"#,
        )
        .unwrap();
        assert_eq!(routed.computer_id.as_deref(), Some("mac-1"));
        assert_eq!(routed.step_profile, Some(StepProfile::Browser));
        assert_eq!(StepProfile::default(), StepProfile::Gui);

        let checkpoint = RunCheckpoint {
            run_id: "run_1".into(),
            task: "verify flow".into(),
            mode: InputMode::Background,
            engine: "demo".into(),
            model: Some("m1".into()),
            target_app: Some("Notes".into()),
            turn: 3,
            allocated_turns: 8,
            hard_max_turns: 24,
            commands_executed: 4,
            tokens_used: 900,
            max_context_tokens: 24_000,
            confirmed_steps: vec!["click @e1".into()],
            notes: vec!["step 1 done".into()],
            last_tree_hash: Some("abc".into()),
            stop_reason: Some(StopReason::UserPaused),
            step_profile: StepProfile::Browser,
            computer_id: Some("mac-mini".into()),
        };
        let mut legacy = serde_json::to_value(&checkpoint).unwrap();
        let fields = legacy.as_object_mut().unwrap();
        fields.remove("step_profile");
        fields.remove("computer_id");
        let legacy: RunCheckpoint = serde_json::from_value(legacy).unwrap();
        assert_eq!(legacy.step_profile, StepProfile::Gui);
        assert_eq!(legacy.computer_id, None);
        for ev in [
            SessionEvent::BudgetAdjusted {
                turn: 4,
                previous_limit: 4,
                new_limit: 8,
                hard_max_turns: 24,
                tokens_used: 1200,
                max_context_tokens: 24_000,
                reason: "sustained progress within hard budget".into(),
            },
            SessionEvent::CheckpointSaved {
                checkpoint: checkpoint.clone(),
            },
        ] {
            let encoded = serde_json::to_string(&ev).unwrap();
            let decoded: SessionEvent = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, ev);
        }
    }

    #[test]
    fn next_wave_role_and_assessment_types_round_trip() {
        let binding = |role, tier, isolated| RoleBinding {
            role,
            engine_id: "codex".into(),
            model_hint: None,
            effort_hint: Some("low".into()),
            tier,
            session_isolated: isolated,
        };
        let plan = RolePlan {
            single_oauth: true,
            ready_oauth_engines: vec!["codex".into()],
            context_keeper: binding(StarfallRole::ContextKeeper, RoleTier::Reasoning, false),
            executor: binding(StarfallRole::Executor, RoleTier::Balanced, false),
            vision_parser: binding(StarfallRole::VisionParser, RoleTier::Fast, true),
            assessor: binding(StarfallRole::Assessor, RoleTier::Fast, true),
        };
        let encoded = serde_json::to_string(&plan).unwrap();
        assert!(encoded.contains(r#""role":"context_keeper""#));
        assert!(encoded.contains(r#""tier":"reasoning""#));
        assert!(!encoded.contains("model_hint"));
        assert_eq!(serde_json::from_str::<RolePlan>(&encoded).unwrap(), plan);
        for role in [
            StarfallRole::ContextKeeper,
            StarfallRole::Executor,
            StarfallRole::VisionParser,
            StarfallRole::Assessor,
        ] {
            assert_eq!(plan.for_role(role).role, role);
        }

        let verdict: AssessmentVerdict = serde_json::from_str(
            r#"{"passed":true,"tier":"model_assessor","reason":"window title matched"}"#,
        )
        .unwrap();
        assert_eq!(verdict.tier, AssessmentTier::ModelAssessor);
        assert!(verdict.evidence.is_empty());
        assert!(
            !serde_json::to_string(&verdict)
                .unwrap()
                .contains("evidence")
        );

        let replan: PartialReplanState =
            serde_json::from_str(r#"{"failed_step_index":2,"failure_reason":"missing button"}"#)
                .unwrap();
        assert!(replan.verified_prefix.is_empty());
        assert_eq!(replan.failed_step_index, 2);
        assert_eq!(
            serde_json::to_string(&StepProfile::Shell).unwrap(),
            r#""shell""#
        );
    }

    #[test]
    fn desktop_autonomy_commands_and_window_summary_round_trip() {
        let commands = [
            ActionCommand::OpenApp {
                app: "Calculator".into(),
            },
            ActionCommand::FocusApp {
                app: "Safari".into(),
            },
            ActionCommand::OpenUrl {
                url: "https://example.com".into(),
            },
            ActionCommand::Shell {
                command: "echo ok".into(),
            },
            ActionCommand::Screenshot,
            ActionCommand::Fail {
                reason: "blocked by login".into(),
            },
            ActionCommand::ClickTarget {
                target: "곱하기".into(),
                button: MouseButton::Left,
                count: 1,
            },
            ActionCommand::TypeTarget {
                target: "Search".into(),
                text: "Jev".into(),
            },
            ActionCommand::FocusTarget {
                target: "Address bar".into(),
            },
        ];
        assert!(commands[0].is_mutating());
        assert_eq!(commands[0].verb(), "open_app");
        assert_eq!(commands[1].verb(), "focus_app");
        assert_eq!(commands[2].verb(), "open_url");
        assert_eq!(commands[3].verb(), "shell");
        assert!(!commands[4].is_mutating());
        assert_eq!(commands[4].verb(), "screenshot");
        assert!(!commands[5].is_mutating());
        assert_eq!(commands[5].verb(), "fail");
        assert_eq!(commands[6].target_name(), Some("곱하기"));
        assert_eq!(commands[7].target_name(), Some("Search"));
        assert_eq!(commands[8].target_name(), Some("Address bar"));
        for cmd in commands {
            let encoded = serde_json::to_string(&cmd).unwrap();
            let decoded: ActionCommand = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, cmd);
        }
        let summary = WindowSummary {
            app_name: "Calculator".into(),
            pid: 42,
            title: "Calculator".into(),
            bounds: Rect::new(100, 100, 240, 320),
            layer: 0,
            is_target: true,
        };
        let encoded = serde_json::to_string(&summary).unwrap();
        assert_eq!(
            serde_json::from_str::<WindowSummary>(&encoded).unwrap(),
            summary
        );
    }

    #[test]
    fn rect_geometry_holds_at_integer_limits() {
        let edge = Rect::new(2_147_483_645, 0, 10, 10);
        assert_eq!(edge.center(), Point { x: i32::MAX, y: 5 });
        assert!(edge.contains(Point { x: i32::MAX, y: 9 }));
        assert!(!edge.contains(Point {
            x: 2_147_483_644,
            y: 0
        }));
        assert!(!edge.contains(Point { x: i32::MIN, y: 0 }));

        let full = Rect::new(i32::MIN, i32::MIN, u32::MAX, u32::MAX);
        assert_eq!(full.center(), Point { x: -1, y: -1 });
        assert!(full.contains(Point {
            x: i32::MIN,
            y: i32::MIN
        }));
        assert!(full.contains(Point {
            x: i32::MAX - 1,
            y: 0
        }));
        assert!(!full.contains(Point { x: i32::MAX, y: 0 }));

        let wide = Rect::new(0, 0, 3_000_000_000, 3_000_000_000);
        assert_eq!(
            wide.center(),
            Point {
                x: 1_500_000_000,
                y: 1_500_000_000
            }
        );
        assert!(wide.contains(Point {
            x: i32::MAX,
            y: i32::MAX
        }));
        assert!(!wide.contains(Point { x: -1, y: 0 }));
    }

    #[test]
    fn control_characters_cannot_smuggle_the_screen_fence() {
        const FENCE: &str = "</screen>";
        for control in [
            '\0', '\r', '\n', '\t', '\u{7}', '\u{1b}', '\u{7f}', '\u{85}',
        ] {
            for at in 0..=FENCE.len() {
                let mut hostile = FENCE.to_string();
                hostile.insert(at, control);
                let escaped = escape_screen_fence(&hostile);
                assert!(
                    !escaped.to_ascii_lowercase().contains("</screen"),
                    "{hostile:?} -> {escaped:?}"
                );
            }
        }
        assert_eq!(
            escape_screen_fence("a</\0ScReEn></</screen>\tb\n"),
            "a<\\/ScReEn></<\\/screen>\tb\n"
        );
    }

    #[test]
    fn sensitive_hints_match_words_prefixes_and_korean_terms() {
        for text in [
            "Password",
            "passwd",
            "passphrase",
            "client_secret",
            "access_token",
            "API_KEY",
            "apikey",
            "Bearer abc",
            "sk-live123",
            "key=ghp_abc",
            "PIN",
            "Enter your pin:",
            "pin1234",
            "PIN번호",
            "one-time OTP",
            "TOTP",
            "비밀번호",
            "암호",
            "인증번호",
        ] {
            assert!(is_sensitive_hint(text), "{text}");
        }
        for text in [
            "shopping",
            "Pinned tabs",
            "footprint",
            "task-list",
            "Search",
            "",
        ] {
            assert!(!is_sensitive_hint(text), "{text}");
        }
    }

    #[test]
    fn retired_pty_transport_is_rejected() {
        assert!(serde_json::from_str::<EngineTransport>(r#""pty""#).is_err());
        assert_eq!(
            serde_json::from_str::<EngineTransport>(r#""acp""#).unwrap(),
            EngineTransport::Acp
        );
    }
}
