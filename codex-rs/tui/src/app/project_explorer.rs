//! Project navigation from the conversation's Vim normal mode.

use super::*;
use ratatui::buffer::Buffer;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::text::Span;
use ratatui::widgets::Block;
use ratatui::widgets::Borders;
use ratatui::widgets::List;
use ratatui::widgets::ListItem;
use ratatui::widgets::ListState;
use ratatui::widgets::Padding;
use ratatui::widgets::StatefulWidget;
use ratatui::widgets::Widget;
use std::ffi::OsString;

#[derive(Default)]
pub(super) struct ProjectExplorer {
    launch_options: Vec<OsString>,
    projects: Vec<PathBuf>,
    selection: ListState,
    current_project: Option<usize>,
    pub(super) open: bool,
    leader: bool,
    session_prefix: bool,
    pub(super) picker_cwd: Option<PathBuf>,
    pub(super) pending_project: Option<PathBuf>,
}

impl ProjectExplorer {
    pub(super) fn new(launch_options: Vec<OsString>) -> Self {
        Self {
            launch_options,
            ..Self::default()
        }
    }

    fn open(&mut self, roots: &[PathBuf], cwd: &Path) {
        let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
        self.projects = roots
            .iter()
            .flat_map(|root| std::fs::read_dir(root).into_iter().flatten())
            .filter_map(std::result::Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let path = entry.path();
                (!name.to_string_lossy().starts_with('.') && path.is_dir())
                    .then(|| path.canonicalize().unwrap_or(path))
            })
            .collect();
        self.projects.sort_by(|left, right| {
            left.file_name()
                .cmp(&right.file_name())
                .then(left.cmp(right))
        });
        self.projects.dedup();
        self.current_project = self
            .projects
            .iter()
            .enumerate()
            .filter(|(_, path)| cwd.starts_with(path))
            .max_by_key(|(_, path)| path.components().count())
            .map(|(index, _)| index);
        let selected = self
            .current_project
            .or_else(|| (!self.projects.is_empty()).then_some(0));
        self.selection = ListState::default().with_selected(selected);
        self.open = true;
    }

    pub(super) fn split(&self, screen: Rect) -> (Option<Rect>, Rect) {
        if !self.open {
            return (None, screen);
        }
        let width = (screen.width / 3).clamp(18, 36).min(screen.width / 2);
        (
            Some(Rect::new(screen.x, screen.y, width, screen.height)),
            Rect::new(
                screen.x + width,
                screen.y,
                screen.width - width,
                screen.height,
            ),
        )
    }

    pub(super) fn render(&mut self, area: Rect, buffer: &mut Buffer) {
        let surface = crate::style::quiet_workspace_style().not_dim();
        let accent = crate::style::accent_color_on(surface.bg);
        let panel = Block::default()
            .style(surface)
            .borders(Borders::RIGHT)
            .border_style(crate::style::table_separator_style())
            .padding(Padding::horizontal(1));
        let inner = panel.inner(area);
        panel.render(area, buffer);
        if inner.is_empty() {
            return;
        }

        Line::from("Apps")
            .fg(accent)
            .bold()
            .render(Rect::new(inner.x, inner.y, inner.width, 1), buffer);
        let footer_height = if inner.height >= 8 { 2 } else { 0 };
        let list_top = (inner.y + 2).min(inner.bottom());
        let list_height = inner.bottom().saturating_sub(list_top + footer_height);
        let rows = self.projects.iter().enumerate().map(|(index, path)| {
            let name = path.file_name().unwrap_or(path.as_os_str());
            let duplicate = index
                .checked_sub(1)
                .and_then(|i| self.projects.get(i))
                .into_iter()
                .chain(self.projects.get(index + 1))
                .any(|other| other.file_name() == Some(name));
            let marker = if self.current_project == Some(index) {
                "● "
            } else {
                "  "
            };
            let mut spans = vec![Span::raw(marker), Span::raw(name.to_string_lossy())];
            if duplicate && let Some(parent) = path.parent().and_then(Path::file_name) {
                spans.push(Span::raw(format!("  / {}", parent.to_string_lossy())).dim());
            }
            ListItem::new(Line::from(spans))
        });
        let items = if self.projects.is_empty() {
            vec![ListItem::new("No apps found").dim()]
        } else {
            rows.collect()
        };
        let list = List::new(items)
            .highlight_symbol("▎")
            .highlight_spacing(ratatui::widgets::HighlightSpacing::Always)
            .highlight_style(crate::style::selection_style().bold());
        StatefulWidget::render(
            list,
            Rect::new(inner.x, list_top, inner.width, list_height),
            buffer,
            &mut self.selection,
        );
        if footer_height > 0 {
            let footer_y = inner.bottom() - footer_height;
            for (offset, keys, action) in [
                (0, "↵ / Space", "  New chat"),
                (1, "j/k", "  Move    Esc  Close"),
            ] {
                Line::from(vec![Span::raw(keys).bold(), Span::raw(action)]).render(
                    Rect::new(inner.x, footer_y + offset, inner.width, 1),
                    buffer,
                );
            }
        }
    }
}

impl App {
    pub(super) fn handle_project_explorer_key(
        &mut self,
        tui: &mut tui::Tui,
        key: KeyEvent,
    ) -> bool {
        if self.project_explorer.open
            && (self.overlay.is_some() || !self.chat_widget.no_modal_or_popup_active())
        {
            self.project_explorer.open = false;
            tui.frame_requester().schedule_frame();
            return false;
        }
        let explorer = &mut self.project_explorer;
        if explorer.open {
            if key.kind != KeyEventKind::Release && key.modifiers.is_empty() {
                match key.code {
                    KeyCode::Esc => explorer.open = false,
                    KeyCode::Char('j') | KeyCode::Down => {
                        if let Some(index) = explorer.selection.selected() {
                            explorer
                                .selection
                                .select(Some((index + 1).min(explorer.projects.len() - 1)));
                        }
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        if let Some(index) = explorer.selection.selected() {
                            explorer.selection.select(Some(index.saturating_sub(1)));
                        }
                    }
                    KeyCode::Enter | KeyCode::Char(' ') if key.kind == KeyEventKind::Press => {
                        if let Some(path) = explorer
                            .selection
                            .selected()
                            .and_then(|i| explorer.projects.get(i))
                            .cloned()
                        {
                            explorer.open = false;
                            explorer.pending_project = Some(path);
                        }
                    }
                    _ => {}
                }
                tui.frame_requester().schedule_frame();
            }
            return true;
        }

        if key.kind != KeyEventKind::Press {
            return false;
        }
        // Like the workspace leader guide, wait for the next press or Escape.
        let prefix = std::mem::take(&mut explorer.leader);
        let session_prefix = std::mem::take(&mut explorer.session_prefix);
        if self.overlay.is_some()
            || self.workspace_center_owns_input()
            || self.chat_widget.is_read_only_view()
            || !self.chat_widget.no_modal_or_popup_active()
            || !self
                .chat_widget
                .keymap_contexts()
                .contains(crate::keymap::KeymapContext::VimNormal)
        {
            return false;
        }
        let plain = key.modifiers.is_empty();
        if plain && key.code == KeyCode::Char('g') && session_prefix {
            let cwd = self.chat_widget.config_ref().cwd.as_path();
            let app_root = self
                .config
                .tui_app_directories
                .iter()
                .find_map(|root| {
                    let relative = cwd.strip_prefix(root).ok()?;
                    Some(root.join(relative.components().next()?.as_os_str()))
                })
                .unwrap_or_else(|| cwd.to_path_buf());
            self.project_explorer.picker_cwd = Some(app_root);
            self.cancel_pending_key_chord();
            self.app_event_tx.send(AppEvent::OpenResumePicker);
            return true;
        }
        if plain && prefix {
            match key.code {
                KeyCode::Char('e') => {
                    self.cancel_pending_key_chord();
                    let cwd = self.chat_widget.config_ref().cwd.to_path_buf();
                    self.project_explorer
                        .open(&self.config.tui_app_directories, &cwd);
                    tui.frame_requester().schedule_frame();
                    return true;
                }
                KeyCode::Char('g') => {
                    self.project_explorer.session_prefix = true;
                    self.cancel_pending_key_chord();
                    return true;
                }
                _ => {}
            }
        }
        if plain && key.code == KeyCode::Char(' ') {
            self.project_explorer.leader = !prefix;
            return true;
        }
        if self.keymap.chords.leader.is_pressed(key) {
            self.project_explorer.leader = true;
        }
        false
    }
    pub(super) async fn enter_project(&mut self, tui: &mut tui::Tui, path: &Path) {
        if let Err(err) = open_project(tui, path, &self.project_explorer.launch_options).await {
            self.chat_widget
                .add_error_message(format!("Could not open {}: {err}", path.display()));
        }
        tui.frame_requester().schedule_frame();
    }
}

async fn open_project(
    tui: &mut tui::Tui,
    path: &Path,
    launch_options: &[OsString],
) -> std::io::Result<()> {
    let executable = std::env::current_exe()?;
    let mut command = tokio::process::Command::new(executable);
    command
        .args(launch_options)
        .arg("--cd")
        .arg(path)
        .current_dir(path)
        .kill_on_drop(true);
    let status = tui
        .with_restored(tui::TerminalHandoff::Restore, || async {
            command.status().await
        })
        .await?;
    if !status.success() {
        return Err(std::io::Error::other(format!("Codex exited with {status}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn vim_leader_opens_project_explorer_and_scoped_sessions() -> Result<()> {
        let base = tempfile::tempdir()?;
        let first = base.path().join("dashboard");
        let second = base.path().join("service");
        std::fs::create_dir(&first)?;
        std::fs::create_dir(&second)?;
        let mut app = crate::app::test_support::make_test_app().await;
        app.config.tui_app_directories = vec![base.path().to_path_buf()];
        app.chat_widget.toggle_vim_mode_and_notify();
        let mut tui = crate::tui::test_support::make_test_tui()?;
        let leader = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
        let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;

        for key in [
            KeyCode::Char(' ').into(),
            KeyCode::Char('e').into(),
            KeyCode::Char('j').into(),
        ] {
            app.handle_tui_event(&mut tui, &mut server, TuiEvent::Key(key))
                .await?;
        }
        assert!(app.project_explorer.open);
        assert_eq!(app.project_explorer.selection.selected(), Some(1));
        let conversation = app.render_owned_transcript(&mut tui, Size::new(80, 24))?;
        assert!(conversation.x > 0);
        let buffer = tui.terminal.previous_buffer();
        let header: String = (0..conversation.x)
            .map(|x| buffer[(x, 0)].symbol())
            .collect();
        assert!(header.contains("Apps"));
        app.handle_tui_event(&mut tui, &mut server, TuiEvent::Key(KeyCode::Enter.into()))
            .await?;
        assert_eq!(
            app.project_explorer.pending_project.take(),
            Some(second.canonicalize()?)
        );

        for key in [leader, KeyCode::Char('g').into(), KeyCode::Char('g').into()] {
            app.handle_tui_event(&mut tui, &mut server, TuiEvent::Key(key))
                .await?;
        }
        assert_eq!(
            app.project_explorer.picker_cwd.as_deref(),
            Some(app.chat_widget.config_ref().cwd.as_path()),
        );
        server.shutdown().await?;
        Ok(())
    }
}
