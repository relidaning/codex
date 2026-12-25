use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Component, Path};

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Task {
    pub task_id: String,
    pub goal: String,
    pub allowed_paths: Vec<String>,
    pub verify_commands: Vec<String>,
    pub depends_on: Vec<String>,
}

pub(super) fn safe(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|c| matches!(c,Component::Normal(s) if s!=".git" && s!=".swarm"))
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(super) enum State {
    #[default]
    Pending,
    Running,
    Reported,
    ChangesRequested,
    Accepted,
    Failed,
    TimedOut,
}
use State::*;

#[derive(Debug, Serialize)]
pub(super) struct Node {
    #[serde(flatten)]
    pub task: Task,
    pub state: State,
    pub retries: u8,
    pub report: Value,
    pub worker: Option<String>,
    pub started_ms: Option<i64>,
    pub finished_ms: Option<i64>,
}
impl Node {
    pub fn transition(&mut self, next: State) -> Result<()> {
        ensure!(
            matches!(
                (self.state, next),
                (Pending, Running)
                    | (Running, Reported | Failed | TimedOut)
                    | (Reported, Accepted | ChangesRequested | Failed)
                    | (ChangesRequested, Running | Failed | TimedOut)
            ),
            "illegal transition {:?} -> {next:?}",
            self.state
        );
        if next == ChangesRequested {
            ensure!(self.retries < 1, "retry cap reached");
            self.retries += 1;
        }
        self.state = next;
        Ok(())
    }
    pub fn ready(&self, nodes: &[Node]) -> bool {
        matches!(self.state, Pending | ChangesRequested)
            && self.task.depends_on.iter().all(|d| {
                nodes
                    .iter()
                    .any(|n| n.task.task_id == *d && n.state == Accepted)
            })
    }
}
pub(super) fn plan(tasks: Vec<Task>) -> Result<Vec<Node>> {
    ensure!((1..=32).contains(&tasks.len()), "expected 1 to 32 tasks");
    let mut ids = HashSet::new();
    for t in &tasks {
        ensure!(
            (1..=48).contains(&t.task_id.len())
                && t.task_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && ids.insert(t.task_id.clone()),
            "invalid or duplicate id"
        );
        ensure!(
            !t.goal.trim().is_empty() && t.allowed_paths.iter().all(|p| safe(p)),
            "empty goal or unsafe path"
        );
        ensure!(
            !t.verify_commands.is_empty() && t.verify_commands.iter().all(|s| !s.trim().is_empty()),
            "verification required"
        );
    }
    let mut done = HashSet::new();
    while done.len() < tasks.len() {
        let before = done.len();
        for t in &tasks {
            if t.depends_on.iter().all(|d| done.contains(d)) {
                done.insert(t.task_id.clone());
            }
        }
        ensure!(done.len() > before, "cycle or unknown dependency");
    }
    Ok(tasks
        .into_iter()
        .map(|task| Node {
            task,
            state: Pending,
            retries: 0,
            report: Value::Null,
            worker: None,
            started_ms: None,
            finished_ms: None,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn task(id: &str, deps: &[&str]) -> Task {
        Task {
            task_id: id.into(),
            goal: id.into(),
            allowed_paths: vec![],
            verify_commands: vec!["true".into()],
            depends_on: deps.iter().map(|d| d.to_string()).collect(),
        }
    }
    #[test]
    fn unlock() {
        let mut v = plan(vec![task("a", &[]), task("b", &["a"])]).unwrap();
        for s in [Running, Reported, Accepted] {
            assert!(!v[1].ready(&v));
            v[0].transition(s).unwrap();
        }
        assert!(v[1].ready(&v));
        assert!(plan(vec![task("a", &["a"])]).is_err());
    }
    #[test]
    fn terminal_and_retry() {
        let mut n = plan(vec![task("a", &[])]).unwrap().remove(0);
        assert!(n.transition(Accepted).is_err());
        for s in [Running, Reported, ChangesRequested, Running, Reported] {
            n.transition(s).unwrap();
        }
        assert!(n.transition(ChangesRequested).is_err());
        n.transition(Failed).unwrap();
        assert!(n.transition(Accepted).is_err());
    }
}
