//! A read-only view of the scheduler's atomic snapshots. Do not infer acceptance from tool logs.
mod logs;
mod timeline;
use super::ChatWidget;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Stylize},
    text::Line,
    widgets::{Block, Borders, Clear, Paragraph, Widget, Wrap},
};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use timeline::Timeline;

#[derive(Default, PartialEq, Copy, Clone)]
enum Page {
    #[default]
    Tasks,
    Details,
    Logs,
    Graph,
    Timeline,
}

#[derive(Default)]
pub(crate) struct Dashboard {
    dir: Option<PathBuf>,
    open: bool,
    pub(crate) focused: bool,
    selected: usize,
    page: Page,
    scroll: u16,
    next_poll: Option<Instant>,
    state: Value,
    progress: Value,
    activity: String,
    logs: String,
    waiting: bool,
}

fn text(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}
fn elapsed(start: &Value, end: i64) -> String {
    let Some(start) = start.as_i64() else {
        return "—".into();
    };
    let secs = end.saturating_sub(start).max(0) / 1000;
    format!("{:02}:{:02}", secs / 60, secs % 60)
}
fn read_small(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    fs::read(path).ok()
}
fn tail(path: &Path) -> Option<String> {
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut f = fs::File::open(path).ok()?;
    let at = f.metadata().ok()?.len().saturating_sub(262144);
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut bytes = Vec::new();
    f.take(262144).read_to_end(&mut bytes).ok()?;
    let bytes = if at > 0 {
        bytes
            .iter()
            .position(|b| *b == b'\n')
            .map(|i| &bytes[i + 1..])
            .unwrap_or_default()
    } else {
        &bytes[..]
    };
    Some(
        String::from_utf8_lossy(bytes)
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .collect(),
    )
}

impl ChatWidget {
    pub(super) fn open_swarm_timeline(&mut self) {
        self.open_swarm_status();
        if self.swarm.open {
            self.swarm.page = Page::Timeline;
            self.swarm.scroll = 0;
        }
    }
    pub(super) fn open_swarm_status(&mut self) {
        let root = self.session_cwd().to_path_buf().join(".swarm");
        if !self
            .swarm
            .dir
            .as_ref()
            .is_some_and(|p| p.parent() == Some(&root))
        {
            let latest = fs::read_dir(&root)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| {
                    e.file_type().is_ok_and(|t| t.is_dir())
                        && uuid::Uuid::parse_str(&e.file_name().to_string_lossy()).is_ok()
                })
                .filter_map(|e| {
                    Some((
                        e.path()
                            .join("state.json")
                            .metadata()
                            .ok()?
                            .modified()
                            .ok()?,
                        e.path(),
                    ))
                })
                .max();
            let Some((_, dir)) = latest else {
                self.add_error_message(
                    "No swarm run here. Start one with /swarm <instruction>.".into(),
                );
                return;
            };
            self.swarm.start(dir);
        }
        self.swarm.page = Page::Tasks;
        self.swarm.scroll = 0;
        self.swarm.open = true;
        self.swarm.focused = true;
        self.swarm.next_poll = None;
        self.request_redraw();
    }

    pub(crate) fn refresh_swarm(&mut self) {
        if !self.swarm.open {
            return;
        }
        let running = self.is_user_turn_pending_or_running();
        if let Some(deadline) = self.swarm.next_poll
            && deadline > Instant::now()
            && running == self.swarm.waiting
        {
            // Other redraws can consume the pending timer before this panel is due.
            if self.swarm.state["finished_ms"].is_null() && (running || !self.swarm.state.is_null())
            {
                self.frame_requester
                    .schedule_frame_in(deadline.saturating_duration_since(Instant::now()));
            }
            return;
        }
        self.swarm.refresh(running);
        if self.swarm.state["finished_ms"].is_null() && (running || !self.swarm.state.is_null()) {
            let delay = Duration::from_millis(750);
            self.swarm.next_poll = Some(Instant::now() + delay);
            self.frame_requester.schedule_frame_in(delay);
        } else {
            self.swarm.next_poll = Some(Instant::now() + Duration::from_secs(2));
        }
    }
}
impl Dashboard {
    pub(super) fn start(&mut self, dir: PathBuf) {
        *self = Self {
            dir: Some(dir),
            open: true,
            waiting: true,
            ..Default::default()
        };
    }
    fn tasks(&self) -> &[Value] {
        self.state["tasks"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    fn refresh(&mut self, running: bool) {
        let Some(dir) = self.dir.as_ref() else { return };
        self.waiting = running;
        if dir.is_symlink() || dir.parent().is_some_and(Path::is_symlink) {
            return;
        }
        if let Some(data) = read_small(&dir.join("state.json"), 8 * 1024 * 1024)
            && let Ok(state) = serde_json::from_slice::<Value>(&data)
        {
            self.state = state;
        }
        self.selected = self.selected.min(self.tasks().len().saturating_sub(1));
        if !self.focused
            && self.page == Page::Tasks
            && self
                .tasks()
                .get(self.selected)
                .is_some_and(|t| t["state"] != "RUNNING")
            && let Some(index) = self.tasks().iter().position(|t| t["state"] == "RUNNING")
        {
            self.selected = index;
        }
        let Some(task) = self.tasks().get(self.selected) else {
            return;
        };
        let id = text(&task["task_id"]);
        if id.is_empty()
            || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            || dir.join("logs").is_symlink()
        {
            return;
        }
        let file = dir.join("logs").join(id);
        self.progress = read_small(&file.with_extension("progress"), 8192)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        self.activity = read_small(&file.with_extension("activity"), 1024)
            .map(|b| {
                String::from_utf8_lossy(&b)
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect()
            })
            .unwrap_or_default();
        if self.page == Page::Logs {
            self.logs = tail(&file.with_extension("log")).unwrap_or_default();
        }
    }
    pub(crate) fn split(&self, area: Rect) -> (Rect, Option<Rect>) {
        if !self.open || area.height < 6 || area.width < 24 {
            return (area, None);
        }
        if area.width >= 88 {
            let width = (area.width / 5 * 2).clamp(40, 64);
            (
                Rect {
                    width: area.width - width,
                    ..area
                },
                Some(Rect {
                    x: area.right() - width,
                    width,
                    ..area
                }),
            )
        } else {
            let height = if self.focused {
                area.height.saturating_sub(3)
            } else {
                area.height / 2
            };
            (
                Rect {
                    y: area.y + height,
                    height: area.height - height,
                    ..area
                },
                Some(Rect { height, ..area }),
            )
        }
    }
    pub(super) fn hide(&mut self) {
        self.open = false;
        self.focused = false;
    }
    pub(crate) fn key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::F(7)
            && key.kind == KeyEventKind::Press
            && key.modifiers.is_empty()
            && self.dir.is_some()
        {
            if self.open {
                self.hide()
            } else {
                self.open = true;
                self.next_poll = None;
            }
            return true;
        }
        if !self.open || key.kind == KeyEventKind::Release || !key.modifiers.is_empty() {
            return false;
        }
        if key.code == KeyCode::F(6) {
            self.focused = !self.focused;
            return true;
        }
        if !self.focused {
            return false;
        }
        let last = self.tasks().len().saturating_sub(1);
        match key.code {
            KeyCode::Esc if self.page != Page::Tasks => self.page = Page::Tasks,
            KeyCode::Esc => {
                self.open = false;
                self.focused = false;
            }
            KeyCode::Enter => self.page = Page::Details,
            KeyCode::Char('l') => self.page = Page::Logs,
            KeyCode::Char('d') => self.page = Page::Graph,
            KeyCode::Char('t') => self.page = Page::Timeline,
            KeyCode::Up if self.page == Page::Tasks => {
                self.selected = self.selected.saturating_sub(1)
            }
            KeyCode::Down if self.page == Page::Tasks => {
                self.selected = (self.selected + 1).min(last)
            }
            KeyCode::Up => {
                self.scroll = self.scroll.saturating_sub(1);
                return true;
            }
            KeyCode::Down => {
                self.scroll = self.scroll.saturating_add(1);
                return true;
            }
            KeyCode::Left => self.selected = self.selected.saturating_sub(1),
            KeyCode::Right => self.selected = (self.selected + 1).min(last),
            _ => return false,
        }
        self.scroll = 0;
        self.next_poll = None;
        true
    }
    pub(crate) fn paint(&self, area: Rect, buf: &mut Buffer) {
        Clear.render(area, buf);
        let accent = if self.focused {
            Color::Cyan
        } else {
            Color::DarkGray
        };
        let title = if self.focused {
            " SWARM · F7 hide · F6 chat "
        } else {
            " SWARM · F7 hide · F6 focus "
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(accent)
            .title(title.bold().cyan());
        let inner = block.inner(area);
        block.render(area, buf);
        if inner.is_empty() {
            return;
        }
        let footer = if self.focused {
            if self.page == Page::Tasks {
                "↑↓ pick  ↵ info  l logs  t time  d DAG"
            } else {
                "↑↓ scroll  ←→ task  Esc back"
            }
        } else {
            "F6 then t timing · ↵ info · l logs"
        };
        Line::from(footer).dim().render(
            Rect {
                y: inner.bottom() - 1,
                height: 1,
                ..inner
            },
            buf,
        );
        let body = Rect {
            height: inner.height - 1,
            ..inner
        };
        let tasks = self.tasks();
        if tasks.is_empty() {
            let msg = if self.waiting {
                "Planning tasks…\nWaiting for the native scheduler."
            } else {
                "No scheduler snapshot. Check the turn for errors and launch the local build with --no-daemon."
            };
            Paragraph::new(msg)
                .wrap(Wrap { trim: false })
                .render(body, buf);
            return;
        }
        let now = self.state["finished_ms"].as_i64().unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64
        });
        let count = |state: &str| tasks.iter().filter(|t| t["state"] == state).count();
        let accepted = count("ACCEPTED");
        let failed = count("FAILED") + count("TIMED_OUT");
        let running = count("RUNNING");
        let total = tasks.len();
        let steps = 128u64.saturating_sub(self.state["remaining_steps"].as_u64().unwrap_or(128));
        let time = elapsed(&self.state["started_ms"], now);
        let limit = self.state["limit"].as_u64().unwrap_or_default();
        let mut lines = vec![
            Line::from(format!(
                "{}% accepted · {accepted}/{total} · {failed} failed",
                100 * accepted / total
            ))
            .bold(),
            Line::from(format!(
                "Workers {running}/{limit}  Steps {steps}/128  {time}"
            ))
            .dim(),
        ];
        let task = &tasks[self.selected];
        let id = text(&task["task_id"]);
        let timeline = Timeline::new(tasks, now);
        if self.page == Page::Tasks {
            lines.push(timeline.summary());
            let visible = (body.height as usize).saturating_sub(9).clamp(1, 10);
            let first = (self.selected + 1).saturating_sub(visible);
            for (i, t) in tasks.iter().enumerate().skip(first).take(visible) {
                let status = text(&t["state"]);
                let color = match status.as_str() {
                    "ACCEPTED" => Color::Green,
                    "FAILED" | "TIMED_OUT" => Color::Red,
                    "RUNNING" => Color::Cyan,
                    "PENDING" => Color::DarkGray,
                    _ => Color::Yellow,
                };
                let duration = elapsed(&t["started_ms"], t["finished_ms"].as_i64().unwrap_or(now));
                let marker = if self.selected == i { "›" } else { " " };
                let retry = t["retries"].as_u64().unwrap_or_default();
                let row = Line::from(format!(
                    "{marker} {:10.10} {status:10} {duration} r{retry}",
                    text(&t["task_id"])
                ))
                .fg(color);
                lines.push(if i == self.selected {
                    row.reversed()
                } else {
                    row
                });
            }
        }
        match self.page {
            Page::Graph => {
                lines.push(Line::from("Prerequisites → task").cyan());
                for t in tasks {
                    let deps = t["depends_on"]
                        .as_array()
                        .map(|v| v.iter().map(text).collect::<Vec<_>>().join(" + "))
                        .unwrap_or_default();
                    lines.push(Line::from(format!(
                        "{} → {} · {}",
                        if deps.is_empty() { "start" } else { &deps },
                        text(&t["task_id"]),
                        text(&t["state"])
                    )));
                }
            }
            Page::Timeline => {
                lines.push(Line::from("Execution timeline").cyan().bold());
                lines.extend(timeline.lines(
                    tasks,
                    &self.state["started_ms"],
                    now,
                    inner.width as usize,
                    self.selected,
                ));
            }
            Page::Logs => {
                lines.push(Line::from(format!("{id} · activity · newest first")).cyan());
                let events = logs::events(&self.logs);
                if events.is_empty() {
                    lines.push(Line::from("No tool activity yet."))
                }
                lines.extend(events);
            }
            Page::Tasks => {
                let worker = text(&task["worker"]);
                lines.push(Line::from(format!("{id} · {worker}")).bold().cyan());
                let brief = if task["state"] == "RUNNING" {
                    text(&self.progress["progress"])
                } else {
                    text(&task["report"]["summary"])
                };
                let brief = if brief.is_empty() {
                    text(&task["goal"])
                } else {
                    brief
                };
                lines.push(Line::from(
                    brief
                        .chars()
                        .take(inner.width as usize * 2)
                        .collect::<String>(),
                ));
                if task["state"] == "RUNNING" && !self.activity.is_empty() {
                    lines.push(Line::from(self.activity.clone()).dim());
                }
            }
            Page::Details => {
                let report = &task["report"];
                let list = |v: &Value| {
                    v.as_array()
                        .into_iter()
                        .flatten()
                        .map(text)
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                lines.push(
                    Line::from(format!("{id} · {}", text(&task["state"])))
                        .cyan()
                        .bold(),
                );
                lines.push(Line::from(format!(
                    "Worker {} · retries {}",
                    text(&task["worker"]),
                    task["retries"].as_u64().unwrap_or(0)
                )));
                let deps = list(&task["depends_on"]);
                if !deps.is_empty() {
                    lines.push(Line::from(format!("After  {deps}")));
                }
                for (label, value) in [
                    ("Error", text(&report["error"])),
                    ("Files changed", list(&report["modified_files"])),
                    ("Commit", text(&report["ref"])),
                    ("Allowed paths", list(&task["allowed_paths"])),
                    ("Last tool", self.activity.clone()),
                    ("Decision", text(&self.progress["decision"])),
                    (
                        "Next",
                        if task["state"] == "RUNNING" {
                            text(&self.progress["next"])
                        } else {
                            String::new()
                        },
                    ),
                ] {
                    if !value.is_empty() {
                        lines.push(Line::from(format!("{label}  {value}")));
                    }
                }
                lines.push(Line::from("Verification").cyan().bold());
                if let Some(checks) = report["checks"].as_array() {
                    for check in checks {
                        let line = Line::from(format!(
                            "Exit {} · {}",
                            check["exit_code"],
                            text(&check["command"])
                        ));
                        lines.push(if check["exit_code"] == 0 {
                            line.green()
                        } else {
                            line.red()
                        });
                    }
                } else {
                    for cmd in task["verify_commands"].as_array().into_iter().flatten() {
                        lines.push(Line::from(format!("Pending  {}", text(cmd))).dim());
                    }
                }
                for row in report["stat"].as_str().unwrap_or_default().lines() {
                    lines.push(Line::from(row.to_owned()).dim());
                }
                for (label, value) in [
                    ("Result", &report["summary"]),
                    ("Risks", &report["risks"]),
                    ("Goal", &task["goal"]),
                ] {
                    if let Some(value) = value.as_str().filter(|s| !s.is_empty()) {
                        lines.push(Line::from(label).cyan().bold());
                        lines.push(Line::from(value.to_owned()));
                    }
                }
            }
        }
        let p = Paragraph::new(lines).wrap(Wrap { trim: false });
        let offset = self.scroll.min(
            p.line_count(body.width)
                .saturating_sub(body.height as usize) as u16,
        );
        p.scroll((offset, 0)).render(body, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn screen(panel: &Dashboard, area: Rect) -> String {
        let mut buf = Buffer::empty(area);
        panel.paint(area, &mut buf);
        buf.content.iter().map(|c| c.symbol()).collect()
    }

    #[test]
    fn swarm_dashboard_tracks_only_its_run_and_reads_logs() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("mine");
        let mut panel = Dashboard::default();
        let full = Rect::new(0, 0, 120, 26);
        assert_eq!(panel.split(full), (full, None));
        panel.start(dir.clone());
        let (chat, side) = panel.split(full);
        let side = side.expect("panel on right");
        assert_eq!(side.x, chat.right());
        assert_eq!(side.right(), full.right());
        assert!(!panel.focused);
        let toggle = KeyEvent::new(KeyCode::F(7), crossterm::event::KeyModifiers::NONE);
        assert!(panel.key(toggle));
        assert_eq!(panel.split(full), (full, None));
        assert!(panel.key(toggle));
        assert!(panel.split(full).1.is_some());
        panel.refresh(true);
        assert!(screen(&panel, side).contains("Planning"));
        fs::create_dir_all(dir.join("logs"))?;
        let state = json!({"limit":3,"remaining_steps":119,"tasks":[
            {"task_id":"a","goal":"first","state":"ACCEPTED","depends_on":[]},
            {"task_id":"b","goal":"second","started_ms":1000,"verify_commands":["check example"],"state":"RUNNING","depends_on":["a"],"worker":"worker_2"}]});
        fs::write(dir.join("state.json"), state.to_string())?;
        fs::write(dir.join("logs/b.progress"), r#"{"progress":"testing"}"#)?;
        fs::write(dir.join("logs/b.log"), "verified output")?;
        panel.refresh(true);
        let key = |code| KeyEvent::new(code, crossterm::event::KeyModifiers::NONE);
        assert!(!panel.key(key(KeyCode::Down)));
        assert!(panel.key(key(KeyCode::F(6))));
        assert!(panel.key(key(KeyCode::Up)));
        assert!(panel.key(key(KeyCode::Down)));
        panel.refresh(true);
        let shown = screen(&panel, side);
        for expected in [
            "50% accepted",
            "Workers 1/3",
            "Steps 9/128",
            "worker_2",
            "testing",
        ] {
            assert!(shown.contains(expected), "{shown}");
        }
        assert!(!shown.contains("check example"));
        panel.key(key(KeyCode::Enter));
        assert!(screen(&panel, side).contains("check example"));
        panel.key(key(KeyCode::Char('d')));
        assert!(screen(&panel, side).contains("a → b"));
        panel.key(key(KeyCode::Char('l')));
        panel.refresh(true);
        assert!(screen(&panel, side).contains("verified output"));
        panel.key(key(KeyCode::Esc));
        panel.key(key(KeyCode::Esc));
        assert_eq!(panel.split(full), (full, None));
        Ok(())
    }

    #[test]
    fn swarm_narrow_layout_preserves_composer() {
        let panel = Dashboard {
            open: true,
            focused: true,
            ..Default::default()
        };
        let (chat, side) = panel.split(Rect::new(0, 0, 72, 18));
        assert_eq!(chat.height, 3);
        assert_eq!(side.expect("stacked").bottom(), chat.y);
    }
}
