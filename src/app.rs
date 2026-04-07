use crate::db::{DbCommand, DbMessage};
use ratatui::layout::Rect;
use regex::Regex;

/// Wrapped line count for scroll bounds (char-based wrap, matches Results error view).
pub(crate) fn wrapped_line_count(text: &str, width: usize) -> usize {
    if width == 0 {
        return text.lines().count().max(1);
    }
    let mut n = 0;
    for line in text.lines() {
        let len = line.chars().count();
        n += if len == 0 {
            1
        } else {
            (len + width - 1) / width
        };
    }
    if n == 0 { 1 } else { n }
}
use tokio::sync::mpsc;
use tui_textarea::{CursorMove, TextArea};

#[derive(Debug, Clone, PartialEq)]
pub enum ActivePane {
    Explorer,
    Editor,
    Results,
}

impl ActivePane {
    pub fn next(&self) -> ActivePane {
        match self {
            ActivePane::Explorer => ActivePane::Editor,
            ActivePane::Editor => ActivePane::Results,
            ActivePane::Results => ActivePane::Explorer,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorMode {
    Normal,
    Insert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VimPending {
    None,
    /// First `g` pressed; next `g` is `gg`.
    G,
    /// First `d` pressed; next `d` is `dd`.
    D,
}

#[derive(Debug, Clone)]
pub struct StatusLine {
    pub connection: String,
    pub message: String,
    pub timing_ms: Option<u64>,
    pub row_count: Option<usize>,
}

pub struct App {
    pub pane: ActivePane,
    pub tables: Vec<String>,
    pub selected_table: usize,
    pub editor: TextArea<'static>,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub result_scroll: usize,
    pub status: StatusLine,
    pub executing: bool,
    pub should_quit: bool,
    pub db_tx: mpsc::Sender<DbCommand>,
    pub db_rx: mpsc::Receiver<DbMessage>,
    /// Bounding boxes of each pane, updated each render frame.
    /// Used to map mouse events to the correct pane.
    pub explorer_area: Rect,
    pub editor_area: Rect,
    pub results_area: Rect,
    /// When true, `explorer_regex_input` filters the table list (live regex).
    pub explorer_filter_active: bool,
    pub explorer_regex_input: String,
    pub editor_mode: EditorMode,
    pub vim_pending: VimPending,
    /// Full query/schema error text; shown in Results pane (scroll with ↑↓). Cleared on success.
    pub results_error: Option<String>,
}

impl App {
    pub fn new(
        connection: String,
        db_tx: mpsc::Sender<DbCommand>,
        db_rx: mpsc::Receiver<DbMessage>,
    ) -> Self {
        App {
            pane: ActivePane::Explorer,
            tables: vec![],
            selected_table: 0,
            editor: TextArea::default(),
            columns: vec![],
            rows: vec![],
            result_scroll: 0,
            status: StatusLine {
                connection,
                message: "Connecting...".to_string(),
                timing_ms: None,
                row_count: None,
            },
            executing: false,
            should_quit: false,
            db_tx,
            db_rx,
            explorer_area: Rect::default(),
            editor_area: Rect::default(),
            results_area: Rect::default(),
            explorer_filter_active: false,
            explorer_regex_input: String::new(),
            editor_mode: EditorMode::Normal,
            vim_pending: VimPending::None,
            results_error: None,
        }
    }

    fn begin_query_execution(&mut self) {
        self.executing = true;
        self.results_error = None;
        self.status.message = "Executing...".to_string();
    }

    /// Max `result_scroll` for the current Results content (table rows or wrapped error text).
    fn results_max_scroll(&self) -> usize {
        if let Some(ref err) = self.results_error {
            let w = self.results_area.width.saturating_sub(2) as usize;
            let h = self.results_area.height.saturating_sub(2) as usize;
            if w == 0 || h == 0 {
                return 0;
            }
            let total = wrapped_line_count(err, w.max(1));
            total.saturating_sub(h.max(1)).max(0)
        } else if self.rows.is_empty() {
            0
        } else {
            self.rows.len().saturating_sub(1).max(0)
        }
    }

    /// Indices into `self.tables` that match the current explorer filter.
    pub fn explorer_visible_indices(&self) -> Vec<usize> {
        if !self.explorer_filter_active || self.explorer_regex_input.is_empty() {
            return (0..self.tables.len()).collect();
        }
        match Regex::new(&self.explorer_regex_input) {
            Ok(re) => self
                .tables
                .iter()
                .enumerate()
                .filter(|(_, name)| re.is_match(name.as_str()))
                .map(|(i, _)| i)
                .collect(),
            Err(_) => (0..self.tables.len()).collect(),
        }
    }

    fn explorer_clamp_selection(&mut self) {
        let vis = self.explorer_visible_indices();
        if vis.is_empty() {
            self.selected_table = 0;
            return;
        }
        if self.selected_table >= vis.len() {
            self.selected_table = vis.len() - 1;
        }
    }

    fn explorer_selected_table_name(&self) -> Option<&str> {
        let vis = self.explorer_visible_indices();
        vis.get(self.selected_table)
            .map(|&i| self.tables[i].as_str())
    }

    pub fn explorer_regex_invalid(&self) -> bool {
        self.explorer_filter_active
            && !self.explorer_regex_input.is_empty()
            && Regex::new(&self.explorer_regex_input).is_err()
    }

    pub fn handle_db_message(&mut self, msg: DbMessage) {
        match msg {
            DbMessage::SchemaLoaded(tables) => {
                self.tables = tables.into_iter().map(|t| t.name).collect();
                self.selected_table = 0;
                self.explorer_filter_active = false;
                self.explorer_regex_input.clear();
                self.results_error = None;
                self.status.message = "Ready".to_string();
            }
            DbMessage::QueryResult { columns, rows, elapsed_ms } => {
                let count = rows.len();
                self.columns = columns;
                self.rows = rows;
                self.result_scroll = 0;
                self.executing = false;
                self.results_error = None;
                self.status.timing_ms = Some(elapsed_ms);
                self.status.row_count = Some(count);
                self.status.message = "Ready".to_string();
            }
            DbMessage::QueryError(e) => {
                self.executing = false;
                self.columns.clear();
                self.rows.clear();
                self.result_scroll = 0;
                self.results_error = Some(e);
                self.status.timing_ms = None;
                self.status.row_count = None;
                self.status.message = "Query failed — full message in Results (↑↓)".to_string();
            }
            DbMessage::SchemaError(e) => {
                self.executing = false;
                self.columns.clear();
                self.rows.clear();
                self.result_scroll = 0;
                self.results_error = Some(e);
                self.status.timing_ms = None;
                self.status.row_count = None;
                self.status.message = "Schema error — full message in Results (↑↓)".to_string();
            }
        }
    }

    pub fn handle_key(&mut self, key: crossterm::event::KeyEvent) {
        use crossterm::event::{KeyCode, KeyModifiers};

        if key.code == KeyCode::Char('q') && key.modifiers == KeyModifiers::CONTROL {
            self.should_quit = true;
            return;
        }

        if key.code == KeyCode::Tab && key.modifiers == KeyModifiers::NONE {
            self.vim_pending = VimPending::None;
            self.pane = self.pane.next();
            return;
        }

        let pane = self.pane.clone();
        match pane {
            ActivePane::Explorer => self.handle_key_explorer(key),
            ActivePane::Editor => self.handle_key_editor(key),
            ActivePane::Results => self.handle_key_results(key),
        }
    }

    fn handle_key_explorer(&mut self, key: crossterm::event::KeyEvent) {
        use crossterm::event::{KeyCode, KeyModifiers};

        if self.explorer_filter_active {
            match key.code {
                KeyCode::Esc => {
                    self.explorer_filter_active = false;
                    self.explorer_regex_input.clear();
                    self.explorer_clamp_selection();
                }
                KeyCode::Backspace => {
                    self.explorer_regex_input.pop();
                    self.explorer_clamp_selection();
                }
                KeyCode::Char(c) if key.modifiers == KeyModifiers::NONE
                    || key.modifiers == KeyModifiers::SHIFT =>
                {
                    self.explorer_regex_input.push(c);
                    self.explorer_clamp_selection();
                }
                KeyCode::Up => {
                    if self.selected_table > 0 {
                        self.selected_table -= 1;
                    }
                }
                KeyCode::Down => {
                    let n = self.explorer_visible_indices().len();
                    if n > 0 && self.selected_table < n - 1 {
                        self.selected_table += 1;
                    }
                }
                KeyCode::Enter => {
                    if let Some(table) = self.explorer_selected_table_name() {
                        let sql = format!("SELECT * FROM {} LIMIT 100", table);
                        self.editor = tui_textarea::TextArea::from(vec![sql.clone()]);
                        self.begin_query_execution();
                        let _ = self.db_tx.try_send(DbCommand::ExecuteQuery(sql));
                    }
                }
                _ => {}
            }
            return;
        }

        match key.code {
            KeyCode::Char('/') if key.modifiers == KeyModifiers::NONE => {
                self.explorer_filter_active = true;
                self.explorer_regex_input.clear();
                self.selected_table = 0;
            }
            KeyCode::Up => {
                if self.selected_table > 0 {
                    self.selected_table -= 1;
                }
            }
            KeyCode::Down => {
                let n = self.explorer_visible_indices().len();
                if n > 0 && self.selected_table < n - 1 {
                    self.selected_table += 1;
                }
            }
            KeyCode::Enter => {
                if let Some(table) = self.explorer_selected_table_name() {
                    let sql = format!("SELECT * FROM {} LIMIT 100", table);
                    self.editor = tui_textarea::TextArea::from(vec![sql.clone()]);
                    self.begin_query_execution();
                    let _ = self.db_tx.try_send(DbCommand::ExecuteQuery(sql));
                }
            }
            _ => {}
        }
    }

    fn handle_key_editor(&mut self, key: crossterm::event::KeyEvent) {
        use crossterm::event::{KeyCode, KeyModifiers};

        if key.code == KeyCode::Enter && key.modifiers == KeyModifiers::CONTROL {
            let sql = self.editor.lines().join("\n");
            if !sql.trim().is_empty() {
                self.begin_query_execution();
                let _ = self.db_tx.try_send(DbCommand::ExecuteQuery(sql));
            }
            return;
        }

        match self.editor_mode {
            EditorMode::Insert => {
                if key.code == KeyCode::Esc && key.modifiers == KeyModifiers::NONE {
                    self.editor_mode = EditorMode::Normal;
                    self.vim_pending = VimPending::None;
                    return;
                }
                self.editor.input(key);
            }
            EditorMode::Normal => self.handle_key_editor_normal(key),
        }
    }

    fn handle_key_editor_normal(&mut self, key: crossterm::event::KeyEvent) {
        use crossterm::event::{KeyCode, KeyModifiers};

        let pending = self.vim_pending;

        match key.code {
            KeyCode::Esc => {
                self.vim_pending = VimPending::None;
            }
            KeyCode::Char('i') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor_mode = EditorMode::Insert;
            }
            KeyCode::Char('I') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::Head);
                self.editor_mode = EditorMode::Insert;
            }
            KeyCode::Char('a') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::Forward);
                self.editor_mode = EditorMode::Insert;
            }
            KeyCode::Char('A') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::End);
                self.editor_mode = EditorMode::Insert;
            }
            KeyCode::Char('o') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::End);
                self.editor.insert_newline();
                self.editor_mode = EditorMode::Insert;
            }
            KeyCode::Char('O') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::Head);
                self.editor.insert_newline();
                self.editor.move_cursor(CursorMove::Up);
                self.editor_mode = EditorMode::Insert;
            }
            KeyCode::Char('h') | KeyCode::Left if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::Back);
            }
            KeyCode::Char('l') | KeyCode::Right if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::Forward);
            }
            KeyCode::Char('j') | KeyCode::Down if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::Down);
            }
            KeyCode::Char('k') | KeyCode::Up if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::Up);
            }
            KeyCode::Char('0') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::Head);
            }
            KeyCode::Home if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::Head);
            }
            KeyCode::End if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::End);
            }
            KeyCode::Char('w') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::WordForward);
            }
            KeyCode::Char('b') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::WordBack);
            }
            KeyCode::Char('e') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::WordEnd);
            }
            KeyCode::Char('{') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::ParagraphBack);
            }
            KeyCode::Char('}') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::ParagraphForward);
            }
            KeyCode::Char('X') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                let _ = self.editor.delete_char();
            }
            KeyCode::Char('x') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                let _ = self.editor.delete_next_char();
            }
            KeyCode::Char('p') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                let _ = self.editor.paste();
            }
            KeyCode::Char('u') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                let _ = self.editor.undo();
            }
            KeyCode::Char('r') if key.modifiers == KeyModifiers::CONTROL => {
                self.vim_pending = VimPending::None;
                let _ = self.editor.redo();
            }
            KeyCode::Char('g') if key.modifiers == KeyModifiers::NONE => {
                if pending == VimPending::G {
                    self.editor.move_cursor(CursorMove::Top);
                    self.vim_pending = VimPending::None;
                } else {
                    self.vim_pending = VimPending::G;
                }
            }
            KeyCode::Char('G') if key.modifiers == KeyModifiers::NONE => {
                self.vim_pending = VimPending::None;
                self.editor.move_cursor(CursorMove::Bottom);
            }
            KeyCode::Char('d') if key.modifiers == KeyModifiers::NONE => {
                if pending == VimPending::D {
                    self.vim_delete_line();
                    self.vim_pending = VimPending::None;
                } else {
                    self.vim_pending = VimPending::D;
                }
            }
            _ => {
                self.vim_pending = VimPending::None;
            }
        }
    }

    fn vim_delete_line(&mut self) {
        self.editor.move_cursor(CursorMove::Head);
        let _ = self.editor.delete_line_by_end();
    }

    pub fn handle_mouse(&mut self, mouse: crossterm::event::MouseEvent) {
        use crossterm::event::{Event, MouseButton, MouseEventKind};

        let col = mouse.column;
        let row = mouse.row;

        let in_explorer = Self::hit(col, row, self.explorer_area);
        let in_editor   = Self::hit(col, row, self.editor_area);
        let in_results  = Self::hit(col, row, self.results_area);

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if in_explorer {
                    self.pane = ActivePane::Explorer;
                    let area = self.explorer_area;
                    // Border is 1 cell thick — content rows start at area.y + 1
                    if row > area.y && row < area.y + area.height - 1 {
                        let index = (row - area.y - 1) as usize;
                        let vis = self.explorer_visible_indices();
                        if index < vis.len() {
                            self.selected_table = index;
                            let table = self.tables[vis[index]].as_str();
                            let sql = format!("SELECT * FROM {} LIMIT 100", table);
                            self.editor = tui_textarea::TextArea::from(vec![sql.clone()]);
                            self.begin_query_execution();
                            let _ = self.db_tx.try_send(DbCommand::ExecuteQuery(sql));
                        }
                    }
                } else if in_editor {
                    self.pane = ActivePane::Editor;
                    self.editor_mode = EditorMode::Insert;
                    self.vim_pending = VimPending::None;
                    self.editor.input(Event::Mouse(mouse));
                } else if in_results {
                    self.pane = ActivePane::Results;
                }
            }
            MouseEventKind::ScrollUp => {
                if in_explorer {
                    if self.selected_table > 0 {
                        self.selected_table -= 1;
                    }
                } else if in_editor {
                    self.editor.input(Event::Mouse(mouse));
                } else if in_results {
                    if self.result_scroll > 0 {
                        self.result_scroll -= 1;
                    }
                }
            }
            MouseEventKind::ScrollDown => {
                if in_explorer {
                    let n = self.explorer_visible_indices().len();
                    if n > 0 && self.selected_table < n - 1 {
                        self.selected_table += 1;
                    }
                } else if in_editor {
                    self.editor.input(Event::Mouse(mouse));
                } else if in_results {
                    if self.result_scroll < self.results_max_scroll() {
                        self.result_scroll += 1;
                    }
                }
            }
            _ => {}
        }
    }

    fn hit(col: u16, row: u16, area: ratatui::layout::Rect) -> bool {
        col >= area.x && col < area.x + area.width
            && row >= area.y && row < area.y + area.height
    }

    fn handle_key_results(&mut self, key: crossterm::event::KeyEvent) {
        use crossterm::event::KeyCode;
        match key.code {
            KeyCode::Down => {
                if self.result_scroll < self.results_max_scroll() {
                    self.result_scroll += 1;
                }
            }
            KeyCode::Up => {
                if self.result_scroll > 0 {
                    self.result_scroll -= 1;
                }
            }
            _ => {}
        }
    }

    pub async fn run(
        &mut self,
        terminal: &mut ratatui::Terminal<ratatui::backend::CrosstermBackend<std::io::Stdout>>,
    ) -> anyhow::Result<()> {
        use crossterm::event::{self, Event};
        use std::time::Duration;

        self.db_tx.send(DbCommand::LoadSchema).await?;

        loop {
            terminal.draw(|f| crate::ui::render(f, self))?;

            if event::poll(Duration::from_millis(50))? {
                match event::read()? {
                    Event::Key(key) => self.handle_key(key),
                    Event::Mouse(mouse) => self.handle_mouse(mouse),
                    _ => {}
                }
            }

            while let Ok(msg) = self.db_rx.try_recv() {
                self.handle_db_message(msg);
            }

            if self.should_quit {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TableInfo;

    fn make_app() -> App {
        let (db_tx, _db_rx) = mpsc::channel(32);
        let (_cmd_tx, db_rx) = mpsc::channel(32);
        App::new("sqlite::memory:".to_string(), db_tx, db_rx)
    }

    #[test]
    fn test_initial_pane_is_explorer() {
        let app = make_app();
        assert_eq!(app.pane, ActivePane::Explorer);
    }

    #[test]
    fn test_pane_cycles() {
        assert_eq!(ActivePane::Explorer.next(), ActivePane::Editor);
        assert_eq!(ActivePane::Editor.next(), ActivePane::Results);
        assert_eq!(ActivePane::Results.next(), ActivePane::Explorer);
    }

    #[test]
    fn test_handle_schema_loaded() {
        let mut app = make_app();
        app.handle_db_message(DbMessage::SchemaLoaded(vec![
            TableInfo { name: "users".to_string() },
            TableInfo { name: "orders".to_string() },
        ]));
        assert_eq!(app.tables, vec!["users", "orders"]);
        assert_eq!(app.status.message, "Ready");
    }

    #[test]
    fn test_handle_query_result() {
        let mut app = make_app();
        app.handle_db_message(DbMessage::QueryResult {
            columns: vec!["id".to_string(), "name".to_string()],
            rows: vec![vec!["1".to_string(), "Alice".to_string()]],
            elapsed_ms: 42,
        });
        assert_eq!(app.columns, vec!["id", "name"]);
        assert_eq!(app.rows.len(), 1);
        assert_eq!(app.status.timing_ms, Some(42));
        assert_eq!(app.status.row_count, Some(1));
        assert!(!app.executing);
    }

    #[test]
    fn test_handle_query_error() {
        let mut app = make_app();
        app.executing = true;
        app.columns = vec!["a".into()];
        app.rows = vec![vec!["1".into()]];
        app.handle_db_message(DbMessage::QueryError("syntax error".to_string()));
        assert!(app.status.message.contains("Query failed"));
        assert_eq!(app.results_error.as_deref(), Some("syntax error"));
        assert!(app.columns.is_empty() && app.rows.is_empty());
        assert!(!app.executing);
    }

    #[test]
    fn test_handle_schema_error() {
        let mut app = make_app();
        app.handle_db_message(DbMessage::SchemaError("conn refused".to_string()));
        assert!(app.status.message.contains("Schema error"));
        assert_eq!(app.results_error.as_deref(), Some("conn refused"));
        assert!(!app.executing);
    }

    #[test]
    fn test_wrapped_line_count() {
        assert_eq!(super::wrapped_line_count("", 10), 1);
        assert_eq!(super::wrapped_line_count("hello", 10), 1);
        assert_eq!(super::wrapped_line_count("abcdefghij", 5), 2);
        assert_eq!(super::wrapped_line_count("a\nb", 5), 2);
    }

    #[test]
    fn test_ctrl_q_quits() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, KeyEventKind, KeyEventState};
        let mut app = make_app();
        app.handle_key(KeyEvent {
            code: KeyCode::Char('q'),
            modifiers: KeyModifiers::CONTROL,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        });
        assert!(app.should_quit);
    }

    #[test]
    fn test_tab_cycles_pane() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, KeyEventKind, KeyEventState};
        let mut app = make_app();
        assert_eq!(app.pane, ActivePane::Explorer);
        app.handle_key(KeyEvent {
            code: KeyCode::Tab,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        });
        assert_eq!(app.pane, ActivePane::Editor);
        app.handle_key(KeyEvent {
            code: KeyCode::Tab,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        });
        assert_eq!(app.pane, ActivePane::Results);
        app.handle_key(KeyEvent {
            code: KeyCode::Tab,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        });
        assert_eq!(app.pane, ActivePane::Explorer);
    }

    #[test]
    fn test_explorer_enter_sends_query() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, KeyEventKind, KeyEventState};
        let mut app = make_app();
        app.tables = vec!["users".to_string()];
        app.selected_table = 0;
        app.handle_key(KeyEvent {
            code: KeyCode::Enter,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        });
        assert!(app.executing);
        assert_eq!(app.status.message, "Executing...");
        // Editor should have been populated with the SELECT statement
        let editor_text = app.editor.lines().join("\n");
        assert!(editor_text.contains("users"), "editor should contain table name");
    }

    #[test]
    fn test_explorer_slash_regex_filter_and_esc_clears() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, KeyEventKind, KeyEventState};
        fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
            KeyEvent {
                code,
                modifiers,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            }
        }
        let mut app = make_app();
        app.tables = vec!["users".into(), "orders".into(), "user_logs".into()];
        app.selected_table = 0;
        app.handle_key(press(KeyCode::Char('/'), KeyModifiers::NONE));
        assert!(app.explorer_filter_active);
        for c in "user".chars() {
            app.handle_key(press(KeyCode::Char(c), KeyModifiers::NONE));
        }
        let vis = app.explorer_visible_indices();
        assert_eq!(vis.len(), 2);
        assert!(vis.contains(&0));
        assert!(vis.contains(&2));
        app.handle_key(press(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.explorer_filter_active);
        assert!(app.explorer_regex_input.is_empty());
        assert_eq!(app.explorer_visible_indices().len(), 3);
    }

    #[test]
    fn test_editor_esc_normal_mode() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, KeyEventKind, KeyEventState};
        let mut app = make_app();
        app.pane = ActivePane::Editor;
        app.editor_mode = EditorMode::Insert;
        app.handle_key(KeyEvent {
            code: KeyCode::Esc,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        });
        assert_eq!(app.editor_mode, EditorMode::Normal);
    }
}
