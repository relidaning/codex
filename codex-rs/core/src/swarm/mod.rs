//! Native /swarm adapter. The turn marker and worker capability are process-local.
mod graph;
mod runtime;
mod workspace;
use crate::function_tool::FunctionCallError;
use crate::session::turn_context::TurnContext;
use crate::tools::context::{ToolInvocation, ToolPayload};
use crate::tools::handlers::multi_agents_common::agent_tool_output;
use crate::tools::registry::{CoreToolRuntime, ToolExecutor, ToolRegistry};
use anyhow::{Result, ensure};
use codex_tools::{ResponsesApiTool, ToolName, ToolSpec};
use graph::Task;
use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use tokio::sync::{Mutex, oneshot};

#[derive(Default)]
pub(crate) struct Parent(AtomicBool, Option<uuid::Uuid>);

impl Parent {
    pub(crate) fn from_prompt(text: &str) -> Self {
        let id = text
            .strip_prefix("/swarm [run=")
            .and_then(|s| s.split_once(']'))
            .and_then(|(id, _)| uuid::Uuid::parse_str(id).ok());
        Self(AtomicBool::new(false), id)
    }
}

#[derive(Debug)]
pub(crate) struct Worker {
    task: Task,
    path: PathBuf,
    log: PathBuf,
    remaining: Arc<AtomicUsize>,
    sender: Mutex<Option<oneshot::Sender<Value>>>,
    stopped: AtomicBool,
}
impl PartialEq for Worker {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
impl Worker {
    pub(crate) fn step(&self) -> bool {
        !self.stopped.load(Ordering::SeqCst)
            && self
                .remaining
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok()
    }
    fn log(&self, value: &Value) -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)?;
        writeln!(file, "{value}")?;
        Ok(())
    }
    // No host network, user environment, home, sockets, or writable checkout.
    async fn check(&self, cmd: &str) -> Result<Value> {
        let mut process = tokio::process::Command::new("/usr/bin/bwrap");
        process.kill_on_drop(true).env_clear().args([
            "--die-with-parent",
            "--unshare-all",
            "--new-session",
            "--ro-bind",
            "/usr",
            "/usr",
        ]);
        for path in ["/bin", "/lib", "/lib64"] {
            if std::path::Path::new(path).exists() {
                process.args(["--ro-bind", path, path]);
            }
        }
        let mut child = process
            .args([
                "--dev",
                "/dev",
                "--proc",
                "/proc",
                "--tmpfs",
                "/tmp",
                "--setenv",
                "HOME",
                "/tmp",
                "--setenv",
                "PATH",
                "/usr/bin:/bin",
                "--ro-bind",
            ])
            .arg(&self.path)
            .args([
                "/work",
                "--ro-bind",
                "/dev/null",
                "/work/.git",
                "--chdir",
                "/work",
                "/bin/sh",
                "-c",
                cmd,
            ])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .stdin(std::process::Stdio::null())
            .spawn()?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("missing stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| anyhow::anyhow!("missing stderr"))?;
        let (stdout, stderr, status) =
            tokio::try_join!(read_check_log(stdout), read_check_log(stderr), child.wait())?;
        let code = status.code().unwrap_or(-1);
        self.log(&json!({"command":cmd,"exit_code":code,"stdout":stdout,"stderr":stderr}))?;
        Ok(
            json!({"command":cmd,"exit_code":code,"stdout":short(&stdout,800),"stderr":short(&stderr,800)}),
        )
    }
    async fn handle(&self, name: &str, args: Value) -> Result<Value> {
        let mut sender = self.sender.lock().await;
        ensure!(
            sender.is_some() && !self.stopped.load(Ordering::SeqCst),
            "worker closed"
        );
        self.log(&json!({"tool":name,"input":args}))?;
        let action = match name {
            "write_file" => args["path"].as_str(),
            "inspect_workspace" => args["command"].as_str(),
            _ => None,
        };
        std::fs::write(
            self.log.with_extension("activity"),
            format!("{name} {}", short(action.unwrap_or_default(), 120)),
        )?;
        let field = |k: &str| {
            args[k]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing {k}"))
        };
        let result = match name {
            "update_progress" => {
                let update = json!({
                    "progress":short(field("progress")?,240),
                    "decision":short(field("decision")?,240),
                    "next":short(field("next")?,240)
                });
                let tmp = self.log.with_extension("tmp");
                std::fs::write(&tmp, serde_json::to_vec(&update)?)?;
                std::fs::rename(tmp, self.log.with_extension("progress"))?;
                json!("updated")
            }
            "inspect_workspace" => self.check(field("command")?).await?,
            "write_file" => {
                workspace::write(
                    &self.path,
                    &self.task.allowed_paths,
                    field("path")?,
                    if args["delete"] == true {
                        None
                    } else {
                        Some(field("contents")?)
                    },
                )?;
                json!("saved")
            }
            "report_result" => {
                let mut checks = vec![];
                let summary = short(field("summary")?, 1000);
                let risks = short(field("risks")?, 600);
                for command in &self.task.verify_commands {
                    checks.push(self.check(command).await?);
                }
                let report = json!({"summary":summary,"risks":risks,"checks":checks});
                self.stopped.store(true, Ordering::SeqCst);
                sender
                    .take()
                    .expect("sender checked under lock")
                    .send(report)
                    .map_err(|_| anyhow::anyhow!("run closed"))?;
                json!("reported")
            }
            _ => anyhow::bail!("unknown worker operation"),
        };
        self.log(&result)?;
        Ok(result)
    }
}
// Keep draining both pipes after the log limit so a noisy check cannot block
// the worker or change its exit status by receiving SIGPIPE.
async fn read_check_log(mut stream: impl tokio::io::AsyncRead + Unpin) -> std::io::Result<String> {
    use tokio::io::AsyncReadExt;
    const LIMIT: u64 = 64 * 1024;
    let mut bytes = Vec::new();
    (&mut stream).take(LIMIT).read_to_end(&mut bytes).await?;
    let omitted = tokio::io::copy(&mut stream, &mut tokio::io::sink()).await?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if omitted > 0 {
        text.push_str(&format!("\n[{omitted} bytes omitted]"));
    }
    Ok(text)
}

fn short(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub(crate) fn register(turn: &TurnContext, registry: &mut ToolRegistry) -> bool {
    if turn.config.swarm_worker.is_some() {
        for name in [
            "inspect_workspace",
            "write_file",
            "update_progress",
            "report_result",
        ] {
            registry.add(Handler(name));
        }
    } else if turn.extension_data.get::<Parent>().is_some() {
        registry.add(Handler("list_swarm_files"));
        registry.add(Handler("run_swarm"));
    } else {
        return false;
    }
    true
}
struct Handler(&'static str);
impl CoreToolRuntime for Handler {
    fn matches_kind(&self, payload: &ToolPayload) -> bool {
        matches!(payload, ToolPayload::Function { .. })
    }
}
impl ToolExecutor<ToolInvocation> for Handler {
    // Swarm builds a restricted direct router with no code-mode exec wrapper.
    // Model visibility still consults the model's preferred tool mode.
    fn exposure(&self) -> codex_tools::ToolExposure {
        codex_tools::ToolExposure::DirectModelOnly
    }

    fn tool_name(&self) -> ToolName {
        ToolName::plain(self.0)
    }
    fn spec(&self) -> ToolSpec {
        let string = json!({"type":"string"});
        let strings = json!({"type":"array","items":string});
        let (description, properties) = match self.0 {
            "list_swarm_files" => (
                "Find tracked repository paths before planning. Pass a substring or the empty string.",
                json!({"contains":string}),
            ),
            "run_swarm" => (
                "Submit one DAG of up to 32 worker tasks. Use unique alphanumeric IDs, narrow relative file paths (empty for read only), immutable independent verification shell commands, and prerequisite IDs. Checks run in a read-only Linux checkout with /usr, private /tmp, no network. Accepted tasks are committed automatically.",
                json!({"tasks":{"type":"array","items":{"type":"object","properties":{"task_id":string,"goal":string,"allowed_paths":strings,"verify_commands":strings,"depends_on":strings},"required":["task_id","goal","allowed_paths","verify_commands","depends_on"],"additionalProperties":false}}}),
            ),
            "update_progress" => (
                "Publish a short milestone, decision made, and next action to the user dashboard. Include only observable work and outcomes.",
                json!({"progress":string,"decision":string,"next":string}),
            ),
            "inspect_workspace" => (
                "Inspect the isolated read-only checkout with a short shell command.",
                json!({"command":string}),
            ),
            "write_file" => (
                "Write a complete UTF-8 file under an allowed path. Set delete=true and contents empty to delete.",
                json!({"path":string,"contents":string,"delete":{"type":"boolean"}}),
            ),
            _ => (
                "Finish work. This runs the fixed parent checks and attaches their results and the actual diff.",
                json!({"summary":string,"risks":string}),
            ),
        };
        let required = properties
            .as_object()
            .expect("static properties")
            .keys()
            .collect::<Vec<_>>();
        let parameters = json!({
            "type":"object", "properties":properties, "required":required, "additionalProperties":false
        });
        ToolSpec::Function(ResponsesApiTool {
            name: self.0.into(),
            description: description.into(),
            strict: false,
            defer_loading: None,
            output_schema: None,
            parameters: serde_json::from_value(parameters).expect("static swarm schema"),
        })
    }
    fn handle(&self, inv: ToolInvocation) -> codex_tools::ToolExecutorFuture<'_> {
        Box::pin(async move {
            let result: Result<Value> = async {
                let ToolPayload::Function { arguments } = &inv.payload else {
                    anyhow::bail!("expected function")
                };
                let mut args: Value = serde_json::from_str(arguments)?;
                if let Some(worker) = &inv.step_context.turn.config.swarm_worker {
                    worker.handle(self.0, args).await
                } else if self.0 == "list_swarm_files" {
                    let root = runtime::local_root(&inv)?;
                    let filter = args["contains"].as_str().unwrap_or_default();
                    workspace::tracked_paths(root.as_path(), filter)
                } else {
                    runtime::run(
                        &inv,
                        serde_json::from_value(
                            args.get_mut("tasks").map(Value::take).unwrap_or_default(),
                        )?,
                    )
                    .await
                }
            }
            .await;
            result
                .map(|v| agent_tool_output(self.0, v))
                .map_err(|e| FunctionCallError::RespondToModel(e.to_string()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn noisy_check_drains_and_bounds_logs() {
        let bytes = vec![b'x'; 1024 * 1024];
        let mut stream = bytes.as_slice();
        let log = read_check_log(&mut stream).await.unwrap();
        assert!(stream.is_empty());
        assert_eq!(
            log,
            format!("{}\n[983040 bytes omitted]", "x".repeat(65536))
        );
        assert_eq!(read_check_log(&b"ok"[..]).await.unwrap(), "ok");
    }

    #[test]
    fn swarm_tool_schemas() {
        for name in [
            "run_swarm",
            "list_swarm_files",
            "update_progress",
            "report_result",
            "write_file",
            "inspect_workspace",
        ] {
            assert_eq!(
                Handler(name).exposure(),
                codex_tools::ToolExposure::DirectModelOnly
            );
            let ToolSpec::Function(spec) = Handler(name).spec() else {
                panic!("expected function")
            };
            assert_eq!(spec.name, name);
            assert_eq!(
                serde_json::to_value(spec.parameters).expect("schema")["type"],
                "object"
            );
        }
    }

    #[tokio::test]
    async fn swarm_report_uses_real_exit_status() -> Result<()> {
        if !std::path::Path::new("/usr/bin/bwrap").exists() {
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("checkout");
        std::fs::create_dir(&path)?;
        std::fs::write(path.join(".git"), "private")?;
        let (tx, rx) = oneshot::channel();
        let worker = Worker {
            task: Task {
                task_id: "test".into(),
                goal: "verify".into(),
                depends_on: vec![],
                allowed_paths: vec![],
                verify_commands: vec![
                    "echo diagnostic >&2; exit 9".into(),
                    "touch forbidden".into(),
                ],
            },
            path,
            log: dir.path().join("test.log"),
            remaining: Arc::new(AtomicUsize::new(1)),
            sender: Mutex::new(Some(tx)),
            stopped: AtomicBool::new(false),
        };
        assert!(worker.step());
        assert!(!worker.step());
        assert!(
            worker
                .handle("write_file", json!({"path":"file","contents":"x"}))
                .await
                .is_err()
        );
        worker
            .handle(
                "report_result",
                json!({"summary":"ok","risks":"","checks":[{"exit_code":0}]}),
            )
            .await?;
        let report = rx.await?;
        assert_eq!(report["checks"][0]["exit_code"], 9);
        assert_eq!(report["checks"][0]["stderr"], "diagnostic\n");
        assert_ne!(report["checks"][1]["exit_code"], 0);
        assert!(!worker.path.join("forbidden").exists());
        assert!(std::fs::read_to_string(&worker.log)?.contains("diagnostic"));
        Ok(())
    }
}
