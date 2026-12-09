//! Read the account windows from the Codex app server. The 0.172.0 types come from
//! `codex app-server generate-ts`, in `InitializeParams` and `v2/GetAccountRateLimitsResponse`.

use super::reset_time;
use crate::acp::{AgentSpec, HUB_TOKEN_VAR};
use crate::confine::Confine;
use anyhow::{Context, bail};
use chrono::{DateTime, Utc};
use fronde_protocol::usage::{Window, WindowKind};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::time::timeout;

const READ_TIMEOUT: Duration = Duration::from_secs(5);
const EXIT_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(target_os = "linux")]
const TERMINATE_TIMEOUT: Duration = Duration::from_millis(250);
const MAX_LINE_BYTES: u64 = 256 * 1024;

pub(super) struct AppServer {
    spec: AgentSpec,
    confine: Confine,
}

impl AppServer {
    pub(super) fn new(spec: &AgentSpec, confine: &Confine) -> Option<Self> {
        if !cfg!(target_os = "linux") || confine.policy.sandbox.is_none() {
            return None;
        }
        let (_, home) = spec
            .env
            .iter()
            .rev()
            .find(|(name, _)| name == "CODEX_HOME")?;
        // Require the account home that Fronde granted to the agent.
        let home = Path::new(home);
        if !home.is_absolute() || !spec.write.iter().any(|directory| directory == home) {
            return None;
        }
        let mut spec = spec.clone();
        spec.command = ["codex", "app-server", "--listen", "stdio://"]
            .map(str::to_owned)
            .into();
        spec.cwd = spec.home.clone();
        spec.env.retain(|(name, _)| name != HUB_TOKEN_VAR);
        spec.hub_token = "".into();
        spec.system_prompt.clear();
        spec.usage = None;
        Some(Self {
            spec,
            confine: confine.clone(),
        })
    }

    pub(super) async fn read(&self) -> anyhow::Result<Vec<Window>> {
        let helper = self.confine.command(&self.spec)?;
        let _scope = helper
            .unit
            .zip(self.confine.scope.as_ref())
            .map(|(unit, scope)| scope.stop_on_drop(unit));
        let mut command = Command::new(helper.program);
        command
            .args(helper.args)
            .envs(helper.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        // The npm launcher starts the native process as a child.
        #[cfg(target_os = "linux")]
        command.process_group(0);
        let mut child = command
            .spawn()
            .context("cannot start the Codex app server")?;
        let result = timeout(READ_TIMEOUT, exchange(&mut child)).await;
        // The exchange closes standard input. Give the app server time to exit.
        stop(&mut child).await?;
        let reading = result.context("the Codex usage request timed out")??;
        Ok(windows(&reading, Utc::now()))
    }
}

async fn stop(child: &mut Child) -> anyhow::Result<()> {
    if matches!(timeout(EXIT_TIMEOUT, child.wait()).await, Ok(Ok(_))) {
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    if let Some(group) = child
        .id()
        .and_then(|id| i32::try_from(id).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        use rustix::process::{Signal, kill_process_group};
        let _ = kill_process_group(group, Signal::TERM);
        // Keep the group leader until the final signal. Its children can outlive it.
        tokio::time::sleep(TERMINATE_TIMEOUT).await;
        let _ = kill_process_group(group, Signal::KILL);
    }
    child
        .kill()
        .await
        .context("cannot stop the Codex app server")
}

async fn exchange(child: &mut Child) -> anyhow::Result<Value> {
    let mut input = child.stdin.take().context("no app server input")?;
    let output = child.stdout.take().context("no app server output")?;
    let mut output = BufReader::new(output);
    send(&mut input, json!({
        "id": 1,
        "method": "initialize",
        "params": {
            "clientInfo": {"name": "fronde", "title": null, "version": env!("CARGO_PKG_VERSION")},
            "capabilities": null
        }
    })).await?;
    response(&mut output, 1).await?;
    send(&mut input, json!({"method": "initialized"})).await?;
    send(
        &mut input,
        json!({
            "id": 2,
            "method": "account/rateLimits/read",
            "params": {"excludeResetCreditDetails": true}
        }),
    )
    .await?;
    response(&mut output, 2).await
}

async fn send(input: &mut ChildStdin, message: Value) -> std::io::Result<()> {
    input.write_all(format!("{message}\n").as_bytes()).await
}

async fn response(
    output: &mut (impl tokio::io::AsyncBufRead + Unpin),
    id: u64,
) -> anyhow::Result<Value> {
    let mut line = Vec::new();
    loop {
        line.clear();
        (&mut *output)
            .take(MAX_LINE_BYTES)
            .read_until(b'\n', &mut line)
            .await?;
        if line.last() != Some(&b'\n') {
            bail!("missing or incomplete app server response");
        }
        let mut message: Value = serde_json::from_slice(&line)
            .map_err(|_| anyhow::anyhow!("invalid app server message"))?;
        if message["id"].as_u64() == Some(id) && message.get("method").is_none() {
            return message
                .as_object_mut()
                .and_then(|message| message.remove("result"))
                .filter(Value::is_object)
                .context("the app server did not return a result");
        }
    }
}

fn windows(reading: &Value, as_of: DateTime<Utc>) -> Vec<Window> {
    let windows = snapshot_windows(&reading["rateLimitsByLimitId"]["codex"], as_of);
    if windows.is_empty() {
        return snapshot_windows(&reading["rateLimits"], as_of);
    }
    windows
}

fn snapshot_windows(snapshot: &Value, as_of: DateTime<Utc>) -> Vec<Window> {
    let mut windows = Vec::new();
    for (field, default) in [
        ("primary", WindowKind::Session),
        ("secondary", WindowKind::Weekly),
    ] {
        if let Some(window) = snapshot
            .get(field)
            .and_then(|value| window(value, default, as_of))
            && !windows
                .iter()
                .any(|known: &Window| known.kind == window.kind)
        {
            windows.push(window);
        }
    }
    windows
}

fn window(value: &Value, default: WindowKind, as_of: DateTime<Utc>) -> Option<Window> {
    let kind = match &value["windowDurationMins"] {
        Value::Null => default,
        duration => match duration.as_u64()? {
            300 => WindowKind::Session,
            10_080 => WindowKind::Weekly,
            _ => return None,
        },
    };
    let used = value["usedPercent"]
        .as_f64()
        .filter(|used| (0.0..=100.0).contains(used))?
        / 100.0;
    let resets_at = match &value["resetsAt"] {
        Value::Null => None,
        reset => Some(reset_time(kind.clone(), reset, as_of)?),
    };
    Some(Window {
        kind,
        used: Some(used),
        status: None,
        resets_at,
        as_of,
        reset_since_reading: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ignores_an_app_server_request_with_the_same_id() {
        let messages = br#"{"id":2,"method":"account/rateLimits/updated","params":{}}
{"id":2,"result":{"rateLimits":{}}}
"#;
        let mut output = &messages[..];
        assert_eq!(
            response(&mut output, 2).await.unwrap(),
            json!({"rateLimits": {}})
        );
    }

    #[test]
    fn uses_top_level_rate_limits_when_codex_has_no_windows() {
        for codex in [
            json!({}),
            json!({"primary": null, "secondary": null}),
            json!({"primary": {"usedPercent": 101}}),
        ] {
            let reading = json!({
                "rateLimitsByLimitId": {"codex": codex},
                "rateLimits": {"primary": {"usedPercent": 42, "windowDurationMins": 300}},
            });
            let windows = windows(&reading, Utc::now());
            assert_eq!(windows.len(), 1);
            assert_eq!(windows[0].kind, WindowKind::Session);
            assert_eq!(windows[0].used, Some(0.42));
        }
    }
}
