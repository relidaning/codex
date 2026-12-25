# Native swarm runs

From a clean Git root in a trusted, full-access local Linux session, enter
`/swarm <instruction>`. This opts the turn into automatic local commits and
merges. Use a development branch. Codex needs Git with `merge-tree --write-tree`,
a configured Git identity, and working unprivileged Bubblewrap at
`/usr/bin/bwrap`. The selected multi-agent backend must use the v2 native
runtime. The command does not switch the session's backend.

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
