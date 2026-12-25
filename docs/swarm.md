# Native swarm runs

From a clean Git root in a trusted local Linux session, enter
`/swarm <instruction>`. This opts the turn into automatic local commits and
merges. Use a development branch. Codex needs Git with `merge-tree --write-tree`,
a configured Git identity, and working unprivileged Bubblewrap at
`/usr/bin/bwrap`. The selected multi-agent backend must use the v2 native
runtime. The command does not switch the session's backend.

With workspace-write permissions, use a regular checkout with a local
`.git` directory. The parent requests write access to that directory once
when needed for worktrees and local merges. Declining stops the run before
workers start. Task writes remain subject to the workspace path restrictions.
The swarm tools are exposed directly even for Code Mode Only models.

The parent submits one graph through `run_swarm`. Specify narrow repository-relative
paths, prerequisites, and independent checks. A sample tool input follows.

```json
{
  "tasks": [
    {
      "task_id": "guide",
      "goal": "Document how to start the local server",
      "allowed_paths": ["docs/start.md"],
      "verify_commands": ["grep -F 'localhost' docs/start.md"],
      "depends_on": []
    },
    {
      "task_id": "link",
      "goal": "Link the startup guide from the README",
      "allowed_paths": ["README.md"],
      "verify_commands": ["test -f docs/start.md && grep -F 'docs/start.md' README.md"],
      "depends_on": ["guide"]
    }
  ]
}
```

Each worker starts at the latest integrated commit in a detached checkout.
An empty path list makes the worker read-only. Writable paths may name files
or directories. The writer accepts UTF-8 replacements and deletions, rejects
symlinks and ignored paths, and protects common existing test filenames.
Parent checks should cover the requested behavior independently of editable
code. A zero exit status alone cannot establish that tests are adequate.

Workers call `inspect_workspace`, `write_file`, and `report_result` only.
The report handler runs the parent's exact commands under `/bin/sh` in
a read-only checkout with a private network and temporary directory per
command. Host credentials, ignored dependencies, and uncommitted edits are
unavailable. Direct caches and build products to `/tmp` within a check.
Installations that need the host home directory or network will fail.

## Limits and diagnostics

Runs allow 32 tasks, one rework attempt per task, 15 minutes per task
including rework, and 128 shared worker model steps. Parallelism is bounded
by the native child limit and the agents setting (default six). Unmet
dependencies remain pending. A failed check gets one retry on the same
checkout. Merge conflicts leave the target unchanged for that task.
Earlier accepted commits remain integrated.

Inspect `.swarm/<run_id>/state.json` for the current target commit, remaining
steps at the last transition, task specifications, states, retries, and
reports. Reports include the actual changed paths, diff statistics, check
results, and risks. Full tool inputs and outputs live in
`logs/<task_id>.log` inside the run directory. Treat these files as private.
Failed or timed-out tasks retain a patch. If saving a patch fails, the
checkout stays available for manual recovery. A process crash can leave a
checkout listed by `git worktree list`. State is diagnostic and does not
automatically resume a run.

## Live dashboard

Launch the custom executable with `./codex-rs/target/debug/codex --no-daemon`
from the repository root. This keeps the TUI and scheduler on the same build.
A shared stock daemon can otherwise process the instruction as ordinary chat.

Submitting `/swarm <instruction>` opens a panel on the right and leaves the
composer focused. At widths below 88 columns it stacks above the composer.
A launch ID ties the view to that exact run while the parent plans. Use
`/swarm status` to reopen and focus the view. In a fresh chat it finds the
most recently updated run in the current repository.

| Key | Action |
| --- | --- |
| F7 | Hide or restore the dashboard from chat or the panel |
| F6 | Switch focus between chat and the panel |
| ↑ / ↓ | Select a task or scroll the current view |
| Enter | Inspect the selected worker, checks and diff statistics |
| l | Browse tool events from the latest 256 KiB of the selected log, newest first, with exit codes and output excerpts |
| t | Show the execution timeline |
| d | Show each task and its prerequisites |
| ← / → | Change tasks without leaving a detail view |
| Esc | Return to the list, then close the panel without stopping work |

Use `/swarm hide` to hide the dashboard and `/swarm timeline` to open the chart directly.
The timeline uses one colored row per task. Read the elapsed clock below the bars.
`━` marks work and `·` marks idle time. Bars aligned vertically show overlapping
task windows at the chart’s resolution. The legend gives start and end times.
Task labels (A1, A2, …) and colors stay consistent across the timeline and DAG.

Press `d` with the panel focused to follow dependencies from top to bottom.
`●` marks a root, `├` a branch, `╪` a crossing without a join, and `▶` a dependent task.
Wide graphs switch to a compact list of incoming edges to preserve all prerequisites.

Peak counts simultaneous tasks. Parallel time counts each interval with at least
two active tasks once. The scheduler measures task windows including checks and
rework, so overlap does not measure simultaneous model calls.

The panel reads task states, timestamps, concurrency and the shared step counter
from the scheduler. The acceptance percentage counts only accepted tasks.
Each task's elapsed time includes rework. The worker may publish a brief progress
update, decision and next action with `update_progress`. These summaries are
optional and separate from verification. The last tool is recorded directly
by the runtime. The full execution log remains in the run directory.
