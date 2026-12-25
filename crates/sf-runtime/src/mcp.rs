use crate::{
    RuntimeState,
    server::{ModeInput, ObserveInput, RunInput},
};
use anyhow::{Context, Result, bail};
use futures_util::{StreamExt, stream::FuturesUnordered};
use serde::Deserialize;
use serde_json::{Value, json};
use sf_protocol::{ActionCommand, InputMode, RunState};
use std::{
    io::{self, BufRead, Write},
    sync::Arc,
};
use tokio::sync::mpsc;

fn tools() -> Value {
    let mode = json!({"type":"string","enum":["dry_run","background","drive"]});
    let text = json!({"type":"string"});
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name, "description": description,
            "inputSchema": {"type":"object", "properties":properties, "required":required, "additionalProperties":false}
        })
    };
    json!({"tools":[
        tool("starfall_observe", "Read the current desktop UI and semantic changes.", json!({"target_app":text,"force_vision":{"type":"boolean"}}), &[]),
        tool("starfall_run", "Run a desktop task with an engine. Use demo for offline planning.", json!({
            "task":text,"mode":mode,"engine":text,"model":text,"target_app":text,
            "max_turns":{"type":"integer","minimum":1},
            "max_turns_hard":{"type":"integer","minimum":1},
            "max_context_tokens":{"type":"integer","minimum":256},
            "stagnation_limit":{"type":"integer","minimum":1},
            "resume_run_id":text,
            "step_profile":{"type":"string","enum":["gui","browser","shell"]}
        }), &["task"]),
        tool("starfall_act", "Perform one safety-checked action, such as a click_ref with target_ref @e1.", json!({
            "command":{"type":"object","properties":{"op":{"type":"string"}},"required":["op"]},"mode":mode,"target_app":text
        }), &["command"]),
        tool("starfall_stop", "Stop input and release held keys and buttons.", json!({}), &[]),
        tool("starfall_doctor", "Check OS permissions and available engines.", json!({}), &[]),
        tool("starfall_set_mode", "Set the default input mode for future tasks.", json!({"mode":mode}), &["mode"])
    ]})
}

#[derive(Deserialize)]
struct ActInput {
    command: ActionCommand,
    mode: Option<InputMode>,
    target_app: Option<String>,
}

async fn call(state: &RuntimeState, name: &str, args: Value) -> Result<(Value, bool)> {
    let brain = &state.brain;
    let status = match name {
        "starfall_observe" => {
            return Ok((
                state.observation(serde_json::from_value::<ObserveInput>(args)?)?,
                false,
            ));
        }
        "starfall_doctor" => return Ok((json!(brain.doctor_report()), false)),
        "starfall_set_mode" => {
            return Ok((
                state.set_mode(serde_json::from_value::<ModeInput>(args)?.mode),
                false,
            ));
        }
        "starfall_stop" => {
            brain.stop()?;
            return Ok((json!({"ok":true}), false));
        }
        "starfall_run" => {
            let req = serde_json::from_value::<RunInput>(args)?.resolve(state);
            brain.run_task(req, None).await?
        }
        "starfall_act" => {
            let input: ActInput = serde_json::from_value(args).context("Invalid action")?;
            brain
                .act(
                    input.command,
                    input.mode.unwrap_or_else(|| state.mode()),
                    input.target_app,
                    None,
                )
                .await?
        }
        _ => bail!("Unknown tool"),
    };
    Ok((
        json!(status),
        matches!(status.state, RunState::Failed | RunState::Stopped),
    ))
}

fn rpc_error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

pub async fn handle_request(state: &RuntimeState, request: Value) -> Option<Value> {
    let id = &request["id"];
    if request["jsonrpc"] != "2.0"
        || !request["method"].is_string()
        || !(id.is_number() || id.is_string() || id.is_null())
    {
        return Some(rpc_error(&Value::Null, -32600, "Invalid Request"));
    }
    request.get("id")?;
    let params = &request["params"];
    let result = match request["method"].as_str()? {
        "initialize" => {
            let supported = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| supported.contains(v))
                .unwrap_or("2025-11-25");
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"starfall","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => tools(),
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return Some(rpc_error(id, -32602, "Missing tool name"));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Some(rpc_error(id, -32602, "Invalid arguments"));
            }
            let (body, failed) = match call(state, name, args).await {
                Ok(result) => result,
                Err(e) => (json!({"error":e.to_string()}), true),
            };
            json!({"content":[{"type":"text","text":body.to_string()}],"structuredContent":body,"isError":failed})
        }
        _ => return Some(rpc_error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

pub async fn handle_line(state: &RuntimeState, line: &str) -> Option<Value> {
    match serde_json::from_str(line) {
        Ok(request) => handle_request(state, request).await,
        Err(_) => Some(rpc_error(&Value::Null, -32700, "Parse error")),
    }
}

pub async fn run_stdio(state: Arc<RuntimeState>) -> Result<()> {
    let (tx, mut rx) = mpsc::channel(16);
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            if tx.blocking_send(line).is_err() {
                break;
            }
        }
    });
    let mut pending = FuturesUnordered::new();
    let mut eof = false;
    while !eof || !pending.is_empty() {
        tokio::select! {
            biased;
            _ = tokio::signal::ctrl_c() => return state.brain.stop(),
            Some(response) = pending.next(), if !pending.is_empty() => {
                if let Some(response) = response {
                    let mut stdout = io::stdout().lock();
                    writeln!(stdout, "{response}")?;
                    stdout.flush()?;
                }
            }
            message = rx.recv(), if !eof => {
                if let Some(line) = message {
                    let line = line?;
                    let state = &state;
                    pending.push(async move { handle_line(state, &line).await });
                } else {
                    eof = true;
                }
            }
        }
    }
    Ok(())
}
