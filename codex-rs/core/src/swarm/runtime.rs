use super::*;
use crate::agent::api::{AgentInput, AgentTarget, SpawnRequest};
use crate::agent::types::{AgentMessage, MessageDeliveryMode};
use crate::thread_spawn::{self, ThreadCreateRequest};
use crate::turn_timing::now_unix_timestamp_ms as now_ms;
use codex_protocol::protocol::SessionSource;
use futures::stream::{FuturesUnordered, StreamExt};
use graph::{Node, State::*};
use std::{fs, time::Duration};
use tokio::time::{Instant, timeout_at};
use workspace::Tree;

struct Run {
    dir: PathBuf,
    head: String,
    limit: usize,
    started_ms: i64,
    finished_ms: Option<i64>,
    remaining: Arc<AtomicUsize>,
}
impl Run {
    fn save(&self, nodes: &[Node]) -> Result<()> {
        let tmp = self.dir.join("state.tmp");
        #[derive(serde::Serialize)]
        struct Snapshot<'a> {
            limit: usize,
            started_ms: i64,
            finished_ms: Option<i64>,
            head: &'a str,
            remaining_steps: usize,
            tasks: &'a [Node],
        }
        let mut writer = std::io::BufWriter::new(fs::File::create(&tmp)?);
        serde_json::to_writer_pretty(
            &mut writer,
            &Snapshot {
                limit: self.limit,
                started_ms: self.started_ms,
                finished_ms: self.finished_ms,
                head: &self.head,
                remaining_steps: self.remaining.load(Ordering::SeqCst),
                tasks: nodes,
            },
        )?;
        writer.flush()?;
        drop(writer);
        fs::rename(tmp, self.dir.join("state.json"))?;
        Ok(())
    }
}
pub(super) fn local_root(
    inv: &ToolInvocation,
) -> Result<codex_utils_absolute_path::AbsolutePathBuf> {
    let turn = &inv.step_context.turn;
    ensure!(
        turn.multi_agent_version.uses_v2_runtime(),
        "swarm requires native multi_agent_v2"
    );
    ensure!(
        !matches!(turn.session_source, SessionSource::SubAgent(_)),
        "swarm is root-only"
    );
    let cwd = inv
        .step_context
        .environments
        .single_local_environment_cwd()
        .ok_or_else(|| anyhow::anyhow!("swarm requires one local environment"))?;
    let policy = turn.permission_profile().file_system_sandbox_policy();
    ensure!(
        policy.has_full_disk_read_access()
            && policy.can_write_local_path_with_cwd(cwd.as_path(), cwd.as_path())
            && policy.can_write_local_path_with_cwd(&cwd.as_path().join(".swarm"), cwd.as_path()),
        "swarm requires a readable local checkout and workspace-write access"
    );
    Ok(cwd)
}

// A workspace-write session normally protects .git. Ask once through the
// parent turn, before worktree creation, and never confer that grant on worker tools.
async fn authorize_git(inv: &ToolInvocation, root: &std::path::Path) -> Result<()> {
    let policy = inv
        .step_context
        .turn
        .permission_profile()
        .file_system_sandbox_policy();
    if policy.has_full_disk_write_access() {
        return Ok(());
    }
    let git = root.join(".git");
    ensure!(
        git.is_dir() && !git.is_symlink(),
        "workspace-write swarm requires a regular Git checkout with a local .git directory"
    );
    if policy.can_write_local_path_with_cwd(&git, root) {
        return Ok(());
    }
    let env = inv
        .step_context
        .environments
        .single_local_environment()
        .ok_or_else(|| anyhow::anyhow!("no local environment"))?;
    let args = json!({
        "reason":"Allow this swarm to create and remove detached worktrees and merge verified commits into the current local branch?",
        "permissions":{"file_system":{"write":[git]}}
    });
    let request = crate::tools::handlers::PreparedPermissionRequest::parse(&args.to_string(), env)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let expected = request.permissions.clone();
    let response = inv
        .session
        .request_permissions_for_environment(
            &inv.step_context,
            inv.call_id.to_string(),
            request,
            inv.cancellation_token.clone(),
        )
        .await;
    ensure!(
        response.is_some_and(|r| !r.strict_auto_review && r.permissions == expected),
        "Git write approval was not granted. No workers started."
    );
    Ok(())
}
pub(super) async fn run(inv: &ToolInvocation, tasks: Vec<Task>) -> Result<Value> {
    let turn = &inv.step_context.turn;
    let cwd = local_root(inv)?;
    let limit = turn.config.agent_max_threads.unwrap_or(6).min(
        turn.config
            .effective_agent_max_threads(turn.multi_agent_version)
            .unwrap_or(6),
    );
    ensure!(limit > 0, "no available child slots");
    let mut nodes = graph::plan(tasks)?;
    let root = cwd.as_path();
    ensure!(
        std::path::Path::new("/usr/bin/bwrap").is_file(),
        "swarm requires Linux bubblewrap"
    );
    let policy = turn.permission_profile().file_system_sandbox_policy();
    for n in &nodes {
        for path in &n.task.allowed_paths {
            ensure!(
                policy.can_write_local_path_with_cwd(&root.join(path), root),
                "protected task path: {path}"
            );
        }
    }
    let head = workspace::target(root)?;
    let marker = turn
        .extension_data
        .get::<Parent>()
        .ok_or_else(|| anyhow::anyhow!("missing /swarm"))?;
    ensure!(!marker.0.swap(true, Ordering::SeqCst), "one run per turn");
    authorize_git(inv, root).await?;
    let parent = root.join(".swarm");
    ensure!(!parent.is_symlink(), "unsafe .swarm directory");
    fs::create_dir_all(&parent)?;
    // Keep run logs and diagnostic patches out of subsequent commits.
    match fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(parent.join(".gitignore"))
    {
        Ok(mut file) => file.write_all(b"*\n")?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    let id = marker
        .1
        .unwrap_or_else(uuid::Uuid::new_v4)
        .simple()
        .to_string();
    let dir = parent.join(&id);
    fs::create_dir(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    fs::create_dir(dir.join("logs"))?;
    let mut run = Run {
        dir,
        head,
        limit,
        started_ms: now_ms(),
        finished_ms: None,
        remaining: Arc::new(AtomicUsize::new(128)),
    };
    let mut active = FuturesUnordered::new();
    let mut deadlines = vec![None; nodes.len()];
    let mut trees = std::collections::HashMap::new();
    run.save(&nodes)?;
    loop {
        while active.len() < limit
            && !inv.cancellation_token.is_cancelled()
            && run.remaining.load(Ordering::SeqCst) > 0
        {
            let Some(i) = nodes.iter().position(|n| n.ready(&nodes)) else {
                break;
            };
            let n = &mut nodes[i];
            let tree = match trees.remove(&i) {
                Some(t) => t,
                None => Tree::new(root, &run.dir, &n.task.task_id, &run.head)?,
            };
            let deadline =
                *deadlines[i].get_or_insert_with(|| Instant::now() + Duration::from_secs(900));
            let (tx, rx) = oneshot::channel();
            let worker = Arc::new(Worker {
                task: n.task.clone(),
                path: tree.path.clone(),
                log: run.dir.join("logs").join(format!("{}.log", n.task.task_id)),
                remaining: run.remaining.clone(),
                sender: Mutex::new(Some(tx)),
                stopped: AtomicBool::new(false),
            });
            n.transition(Running)?;
            let name = format!("s{}_{}_{}", &id[..8], i, n.retries);
            n.worker = Some(name.clone());
            n.started_ms.get_or_insert_with(now_ms);
            let prompt = format!(
                "Work only through your isolated tools. Call update_progress at meaningful milestones, then report_result when finished. Do not modify tests to bypass verification. Task: {}. Previous report: {}",
                serde_json::to_string(&n.task)?,
                n.report
            );
            active.push(async move {
                let outcome = attempt(inv, worker, name, prompt, deadline, rx).await;
                (i, tree, outcome)
            });
            run.save(&nodes)?;
        }
        let completed = tokio::select! {
            result = active.next() => result,
            _ = tokio::time::sleep(Duration::from_secs(1)) => {
                run.save(&nodes)?;
                continue;
            }
        };
        let Some((i, mut tree, outcome)) = completed else {
            break;
        };
        let n = &mut nodes[i];
        match outcome {
            Err(e) => {
                n.report = json!({"error":e.to_string()});
                n.transition(Failed)?;
            }
            Ok(None) => {
                n.transition(TimedOut)?;
            }
            Ok(Some(mut report)) => {
                n.transition(Reported)?;
                let passed = report["checks"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty() && a.iter().all(|v| v["exit_code"] == 0));
                let (files, stat) = match tree.changes() {
                    Ok(changes) => changes,
                    Err(error) => {
                        n.report = json!({"error":error.to_string()});
                        n.transition(Failed)?;
                        run.save(&nodes)?;
                        continue;
                    }
                };
                let files = files.split_terminator('\0').collect::<Vec<_>>();
                if files.iter().any(|path| {
                    !policy.can_write_local_path_with_cwd(&root.join(path), root)
                        || !n
                            .task
                            .allowed_paths
                            .iter()
                            .any(|allow| std::path::Path::new(path).starts_with(allow))
                }) {
                    n.report = json!({"error":"diff includes a protected or out-of-scope file"});
                    n.transition(Failed)?;
                    n.finished_ms = Some(now_ms());
                    run.save(&nodes)?;
                    continue;
                }
                report["modified_files"] = json!(files);
                report["stat"] = json!(short(&stat, 1500));
                n.report = report;
                run.save(&nodes)?;
                let n = &mut nodes[i];
                if passed {
                    match tree.merge(&run.head, &n.task.task_id) {
                        Ok(head) => {
                            run.head = head;
                            n.report["ref"] = json!(run.head);
                            n.transition(Accepted)?;
                        }
                        Err(e) => {
                            n.report["error"] = json!(short(&e.to_string(), 800));
                            n.transition(Failed)?;
                        }
                    }
                } else if n.retries == 0 {
                    n.transition(ChangesRequested)?;
                    trees.insert(i, tree);
                } else {
                    n.transition(Failed)?;
                }
            }
        }
        if nodes[i].state != ChangesRequested {
            nodes[i].finished_ms = Some(now_ms());
        }
        run.save(&nodes)?;
    }
    run.finished_ms = Some(now_ms());
    run.save(&nodes)?;
    let summaries = nodes
        .iter()
        .map(|n| {
            let r=&n.report;
            json!({"task_id":n.task.task_id,"state":n.state,
                "summary":r["summary"],"risks":r["risks"],"stat":r["stat"],
                "ref":r["ref"],"error":r["error"],
                "exit_codes":r["checks"].as_array().map(|checks|checks.iter().map(|c|&c["exit_code"]).collect::<Vec<_>>())})
        })
        .collect::<Vec<_>>();
    Ok(json!({"run_id":id,"tasks":summaries}))
}

// A cancelled tool future may be dropped without polling its cancellation branch.
struct ActiveChild<'a> {
    invocation: &'a ToolInvocation,
    worker: &'a Worker,
    id: Option<codex_protocol::ThreadId>,
}
impl Drop for ActiveChild<'_> {
    fn drop(&mut self) {
        self.worker.stopped.store(true, Ordering::SeqCst);
        if let Some(id) = self.id.take() {
            let session = self.invocation.session.clone();
            let version = self.invocation.step_context.turn.multi_agent_version;
            tokio::spawn(async move {
                let _ = session
                    .services
                    .agent_control
                    .interrupt(session.thread_id, AgentTarget::Id(id), version)
                    .await;
            });
        }
    }
}

async fn attempt(
    inv: &ToolInvocation,
    worker: Arc<Worker>,
    name: String,
    prompt: String,
    deadline: Instant,
    mut rx: oneshot::Receiver<Value>,
) -> Result<Option<Value>> {
    let session = &inv.session;
    let step = &inv.step_context;
    let control = &session.services.agent_control;
    let mut child = ActiveChild {
        invocation: inv,
        worker: &worker,
        id: None,
    };
    let future = async {
        let (mut settings, _) = thread_spawn::prepare(
            session,
            step,
            &inv.call_id.to_string(),
            ThreadCreateRequest {
                task_name: name,
                fork_mode: None,
                agent_type: Some("worker".into()),
                model: None,
                reasoning_effort: None,
                service_tier: None,
            },
        )
        .await?;
        settings.config.cwd = worker.path.clone().try_into()?;
        if let Some(snapshot) = settings.options.environments.as_mut() {
            for state in &mut snapshot.environments {
                if let crate::environment_selection::TurnEnvironmentState::Ready(env) = state {
                    env.selection.cwd =
                        codex_utils_path_uri::PathUri::from_abs_path(&settings.config.cwd);
                }
            }
        }
        // One-shot workers have no follow-up work after reporting. Keep the
        // normal subscriber and busy checks, and respect shorter user delays.
        settings.config.thread_unload_delay = settings
            .config
            .thread_unload_delay
            .min(Duration::from_secs(2));
        settings.config.swarm_worker = Some(worker.clone());
        let (agent, _) = control
            .spawn(SpawnRequest {
                caller: session.thread_id,
                config: settings.config,
                source: settings.source,
                options: settings.options,
                input: AgentInput::Message {
                    message: AgentMessage::Plaintext(prompt),
                    mode: MessageDeliveryMode::TriggerTurn,
                    source_response_id: None,
                    source_tool_call_id: None,
                },
            })
            .await?;
        child.id = Some(agent.thread_id);
        loop {
            tokio::select! {
                biased;
                report = &mut rx => return Ok::<_,anyhow::Error>(Some(report?)),
                _ = tokio::time::sleep(Duration::from_secs(2)) => {
                    let agents = control.list(session.thread_id,step.turn.parent_thread_id,&step.turn.session_source,None).await?;
                    if agents.iter().any(|a|a.thread_id==agent.thread_id && crate::agent::status::is_final(&a.status)) {
                        return Ok(Some(rx.try_recv().map_err(|_|anyhow::anyhow!("worker exited without report_result"))?));
                    }
                }
            }
        }
    };
    let result = tokio::select! {
        _ = inv.cancellation_token.cancelled() => Ok(None),
        r = timeout_at(deadline, future) => r.unwrap_or(Ok(None)),
    };
    worker.stopped.store(true, Ordering::SeqCst);
    if let Some(id) = child.id {
        control
            .interrupt(
                session.thread_id,
                AgentTarget::Id(id),
                step.turn.multi_agent_version,
            )
            .await?;
        child.id = None;
    }
    result
}
