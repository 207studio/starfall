use super::*;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sf_protocol::{ActionCommand, DisplayInfo, InputMode, PermissionState, Point, UiTreeSnapshot};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WireFrame {
    pub width: u32,
    pub height: u32,
    pub bytes_per_row: usize,
    pub bgra_b64: String,
    pub display: DisplayInfo,
    pub timestamp_ms: i64,
}

impl WireFrame {
    pub fn from_raw(frame: RawFrame) -> Self {
        Self {
            width: frame.width,
            height: frame.height,
            bytes_per_row: frame.bytes_per_row,
            bgra_b64: base64::engine::general_purpose::STANDARD.encode(&frame.bgra),
            display: frame.display,
            timestamp_ms: frame.timestamp_ms,
        }
    }

    pub fn into_raw(self) -> Result<RawFrame> {
        let bgra = base64::engine::general_purpose::STANDARD
            .decode(self.bgra_b64.as_bytes())
            .context("invalid base64 frame")?;
        let min_stride = (self.width as usize)
            .checked_mul(4)
            .context("frame width overflow")?;
        let required = self
            .bytes_per_row
            .checked_mul(self.height as usize)
            .context("frame height overflow")?;
        ensure!(
            self.width > 0
                && self.height > 0
                && self.bytes_per_row >= min_stride
                && bgra.len() >= required,
            "invalid wire frame dimensions"
        );
        Ok(RawFrame {
            width: self.width,
            height: self.height,
            bytes_per_row: self.bytes_per_row,
            bgra,
            display: self.display,
            timestamp_ms: self.timestamp_ms,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum OsRpcRequest {
    CheckPermissions {
        prompt: bool,
    },
    Displays,
    Windows {
        target_app: Option<String>,
    },
    CaptureTree {
        target_app: Option<String>,
        max_nodes: usize,
    },
    CaptureScreen {
        display_id: Option<u32>,
        exclude_bundle_ids: Vec<String>,
    },
    Execute {
        cmd: ActionCommand,
        mode: InputMode,
        tree: Option<Box<UiTreeSnapshot>>,
        target_app: Option<String>,
    },
    ReleaseAll,
    CapabilityProbes,
    FastWindowProbe {
        target_app: Option<String>,
    },
    InspectPoint {
        point: Point,
        target_app: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OsRpcResponse {
    Permissions {
        state: PermissionState,
    },
    Displays {
        displays: Vec<DisplayInfo>,
    },
    Windows {
        windows: Vec<WindowInfo>,
    },
    Tree {
        tree: UiTreeSnapshot,
    },
    Screen {
        frame: WireFrame,
    },
    Executed {
        outcome: ExecOutcome,
    },
    Ok,
    Capabilities {
        probes: Vec<CapabilityProbe>,
    },
    WindowProbe {
        probe: Option<WindowProbe>,
    },
    Inspected {
        info: Option<BTreeMap<String, String>>,
    },
    Error {
        message: String,
    },
}

pub fn dispatch_rpc(backend: &dyn OsBackend, req: OsRpcRequest) -> OsRpcResponse {
    match req {
        OsRpcRequest::CheckPermissions { prompt } => OsRpcResponse::Permissions {
            state: backend.check_permissions(prompt),
        },
        OsRpcRequest::Displays => match backend.displays() {
            Ok(displays) => OsRpcResponse::Displays { displays },
            Err(e) => OsRpcResponse::Error {
                message: e.to_string(),
            },
        },
        OsRpcRequest::Windows { target_app } => match backend.windows(target_app.as_deref()) {
            Ok(windows) => OsRpcResponse::Windows { windows },
            Err(e) => OsRpcResponse::Error {
                message: e.to_string(),
            },
        },
        OsRpcRequest::CaptureTree {
            target_app,
            max_nodes,
        } => match backend.capture_tree(target_app.as_deref(), max_nodes) {
            Ok(tree) => OsRpcResponse::Tree { tree },
            Err(e) => OsRpcResponse::Error {
                message: e.to_string(),
            },
        },
        OsRpcRequest::CaptureScreen {
            display_id,
            exclude_bundle_ids,
        } => match backend.capture_screen(display_id, &exclude_bundle_ids) {
            Ok(frame) => OsRpcResponse::Screen {
                frame: WireFrame::from_raw(frame),
            },
            Err(e) => OsRpcResponse::Error {
                message: e.to_string(),
            },
        },
        OsRpcRequest::Execute {
            cmd,
            mode,
            tree,
            target_app,
        } => match backend.execute(&cmd, mode, tree.as_deref(), target_app.as_deref()) {
            Ok(outcome) => OsRpcResponse::Executed { outcome },
            Err(e) => OsRpcResponse::Error {
                message: e.to_string(),
            },
        },
        OsRpcRequest::ReleaseAll => match backend.release_all() {
            Ok(()) => OsRpcResponse::Ok,
            Err(e) => OsRpcResponse::Error {
                message: e.to_string(),
            },
        },
        OsRpcRequest::CapabilityProbes => OsRpcResponse::Capabilities {
            probes: backend.capability_probes(),
        },
        OsRpcRequest::FastWindowProbe { target_app } => OsRpcResponse::WindowProbe {
            probe: backend.fast_window_probe(target_app.as_deref()),
        },
        OsRpcRequest::InspectPoint { point, target_app } => OsRpcResponse::Inspected {
            info: backend.inspect_point(point, target_app.as_deref()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpc_roundtrip_serves_all_os_backend_operations() {
        let mock = MockOsBackend::new();
        let tree_req = serde_json::to_value(&OsRpcRequest::CaptureTree {
            target_app: None,
            max_nodes: 50,
        })
        .unwrap();
        let tree_resp = dispatch_rpc(&mock, serde_json::from_value(tree_req).unwrap());
        let OsRpcResponse::Tree { tree } = tree_resp else {
            panic!("expected tree");
        };
        assert_eq!(tree.app_name, "Directory");

        let screen_resp = dispatch_rpc(
            &mock,
            OsRpcRequest::CaptureScreen {
                display_id: None,
                exclude_bundle_ids: vec![],
            },
        );
        let OsRpcResponse::Screen { frame } = screen_resp else {
            panic!("expected screen");
        };
        let raw = frame.into_raw().unwrap();
        assert_eq!(raw.width, 1280);

        let exec_resp = dispatch_rpc(
            &mock,
            OsRpcRequest::Execute {
                cmd: ActionCommand::ClickRef {
                    target_ref: "@e2".into(),
                    button: MouseButton::Left,
                    count: 1,
                },
                mode: InputMode::Background,
                tree: Some(Box::new(tree)),
                target_app: None,
            },
        );
        let OsRpcResponse::Executed { outcome } = exec_resp else {
            panic!("expected executed");
        };
        assert!(outcome.ok);
        assert!(outcome.outcome.is_confirmed());
    }
}
