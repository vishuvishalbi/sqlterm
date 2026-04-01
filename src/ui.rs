use crate::app::{ActivePane, App};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, List, ListItem, ListState, Paragraph, Row, Table, TableState},
    Frame,
};

pub fn render(f: &mut Frame, app: &mut App) {
    let size = f.area();

    // Split terminal: main area + status bar (1 line)
    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(0), Constraint::Length(1)])
        .split(size);

    let main_area = root[0];
    let status_area = root[1];

    // Split main area: explorer (25%) + right (75%)
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(25), Constraint::Percentage(75)])
        .split(main_area);

    let explorer_area = columns[0];
    app.explorer_area = explorer_area;

    // Split right: editor (50%) + results (50%)
    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(columns[1]);

    let editor_area = right[0];
    let results_area = right[1];
    app.editor_area = editor_area;
    app.results_area = results_area;

    render_explorer(f, explorer_area, app);
    render_editor(f, editor_area, app);
    render_results(f, results_area, app);
    render_status(f, status_area, app);
}

fn active_style(is_active: bool) -> Style {
    if is_active {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default()
    }
}

fn render_explorer(f: &mut Frame, area: Rect, app: &App) {
    let is_active = app.pane == ActivePane::Explorer;
    let block = Block::default()
        .borders(Borders::ALL)
        .title("Explorer")
        .border_style(active_style(is_active));

    let items: Vec<ListItem> = app
        .tables
        .iter()
        .map(|name| ListItem::new(name.as_str()))
        .collect();

    let list = List::new(items)
        .block(block)
        .highlight_symbol("▶ ")
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED));

    let mut state = ListState::default();
    if !app.tables.is_empty() {
        state.select(Some(app.selected_table));
    }

    f.render_stateful_widget(list, area, &mut state);
}

fn render_editor(f: &mut Frame, area: Rect, app: &App) {
    let is_active = app.pane == ActivePane::Editor;
    let block = Block::default()
        .borders(Borders::ALL)
        .title("Editor  [Ctrl+Enter to run]")
        .border_style(active_style(is_active));

    let mut textarea = app.editor.clone();
    textarea.set_block(block);
    textarea.set_cursor_line_style(Style::default());
    if is_active {
        textarea.set_cursor_style(Style::default().add_modifier(Modifier::REVERSED));
    } else {
        textarea.set_cursor_style(Style::default());
    }
    f.render_widget(&textarea, area);
}

fn render_results(f: &mut Frame, area: Rect, app: &App) {
    let is_active = app.pane == ActivePane::Results;
    let block = Block::default()
        .borders(Borders::ALL)
        .title("Results")
        .border_style(active_style(is_active));

    if app.columns.is_empty() {
        let msg = if app.executing { "Executing..." } else { "No results" };
        let p = Paragraph::new(msg).block(block);
        f.render_widget(p, area);
        return;
    }

    let header_cells: Vec<Cell> = app
        .columns
        .iter()
        .map(|c| Cell::from(c.as_str()).style(Style::default().add_modifier(Modifier::BOLD)))
        .collect();
    let header = Row::new(header_cells).style(Style::default().fg(Color::Yellow));

    let visible = &app.rows[app.result_scroll..];
    let data_rows: Vec<Row> = visible
        .iter()
        .map(|row| Row::new(row.iter().map(|cell| Cell::from(cell.as_str()))))
        .collect();

    let widths: Vec<Constraint> = app
        .columns
        .iter()
        .map(|_| Constraint::Min(12))
        .collect();

    let table = Table::new(data_rows, widths)
        .header(header)
        .block(block);

    let mut state = TableState::default();
    f.render_stateful_widget(table, area, &mut state);
}

fn render_status(f: &mut Frame, area: Rect, app: &App) {
    let timing = app
        .status
        .timing_ms
        .map(|ms| format!(" | {}ms", ms))
        .unwrap_or_default();
    let rows = app
        .status
        .row_count
        .map(|n| format!(" | {} rows", n))
        .unwrap_or_default();

    let text = Line::from(vec![
        Span::styled(" [●] ", Style::default().fg(Color::Green)),
        Span::raw(app.status.connection.as_str()),
        Span::raw(timing),
        Span::raw(rows),
        Span::raw("  "),
        Span::styled(app.status.message.as_str(), Style::default().fg(Color::White)),
        Span::raw("  Tab:focus  Ctrl+Enter:run  Ctrl+Q:quit"),
    ]);

    let p = Paragraph::new(text).style(Style::default().bg(Color::DarkGray));
    f.render_widget(p, area);
}
