use crate::app::{ActivePane, App, EditorMode};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, List, ListItem, Paragraph, Row, Table, TableState, Wrap},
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

    // Fixed explorer width + Min(0) remainder (Fill + Flex::Start can collapse oddly in some builds).
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(30), Constraint::Min(0)])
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

fn render_explorer(f: &mut Frame, area: Rect, app: &mut App) {
    let is_active = app.pane == ActivePane::Explorer;
    let title = if app.explorer_filter_active {
        let bad = if app.explorer_regex_invalid() { " (invalid regex)" } else { "" };
        format!("Explorer  /{}/{}", app.explorer_regex_input, bad)
    } else if app.explorer_db_picker {
        "Explorer  databases  [ → tables".to_string()
    } else if !app.databases.is_empty() {
        "Explorer  tables  [ → databases".to_string()
    } else {
        "Explorer  [/ filter]".to_string()
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(active_style(is_active));

    let vis = app.explorer_visible_indices();
    let items: Vec<ListItem<'static>> = vis
        .iter()
        .filter_map(|&i| {
            app.explorer_item_name(i)
                .map(|s| ListItem::new(s.to_string()))
        })
        .collect();

    let list = List::new(items)
        .block(block)
        .highlight_symbol("▶ ")
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED));

    if vis.is_empty() {
        app.explorer_list_state.select(None);
    } else {
        let sel = app.selected_table.min(vis.len().saturating_sub(1));
        app.explorer_list_state.select(Some(sel));
    }

    f.render_stateful_widget(
        list,
        area,
        &mut app.explorer_list_state,
    );
}

fn render_editor(f: &mut Frame, area: Rect, app: &mut App) {
    let is_active = app.pane == ActivePane::Editor;
    let mode = match app.editor_mode {
        EditorMode::Normal => "NORMAL",
        EditorMode::Insert => "INSERT",
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(
            "Editor  [{}]  ^/$ line  11h repeat  click=place cursor  Ctrl+Enter run",
            mode
        ))
        .border_style(active_style(is_active));

    app.editor.set_block(block);
    app.editor.set_cursor_line_style(Style::default());
    if is_active {
        app.editor
            .set_cursor_style(Style::default().add_modifier(Modifier::REVERSED));
    } else {
        app.editor.set_cursor_style(Style::default());
    }
    f.render_widget(&app.editor, area);
}

/// Pad or truncate to `w` Unicode scalar count (good enough for SQL cell text).
fn pad_trunc(s: &str, w: usize) -> String {
    let count = s.chars().count();
    if count >= w {
        s.chars().take(w).collect()
    } else {
        format!("{}{}", s, " ".repeat(w - count))
    }
}

fn results_column_widths(app: &App, visible_row_count: usize) -> Vec<usize> {
    let n = app.columns.len();
    let mut w = vec![3usize; n];
    for (c, name) in app.columns.iter().enumerate() {
        w[c] = w[c].max(name.chars().count());
    }
    let end = (app.result_scroll + visible_row_count).min(app.rows.len());
    for r in app.result_scroll..end {
        if let Some(row) = app.rows.get(r) {
            for c in 0..n {
                if let Some(cell) = row.get(c) {
                    w[c] = w[c].max(cell.chars().count());
                }
            }
        }
    }
    // Wide cap: horizontal scroll shows a viewport; cells are not squeezed to 1 char.
    w.into_iter().map(|x| x.clamp(1, 200)).collect()
}

/// Pick columns `[start..end)` that fit in `inner` terminal columns (counting `│` separators).
fn results_visible_column_span(
    col_widths: &[usize],
    inner: usize,
    first_col: usize,
) -> (usize, usize, Vec<usize>) {
    let n = col_widths.len();
    if n == 0 || inner == 0 {
        return (0, 0, vec![]);
    }
    let start = first_col.min(n.saturating_sub(1));
    let mut used = 0usize;
    let mut end = start;
    while end < n {
        let sep = if end > start { 1 } else { 0 };
        let cw = col_widths[end];
        if used + sep > inner {
            break;
        }
        if used + sep + cw > inner {
            if end == start {
                return (start, start + 1, vec![inner.max(1)]);
            }
            break;
        }
        used += sep + cw;
        end += 1;
    }
    if end > start {
        (start, end, col_widths[start..end].to_vec())
    } else {
        (start, start + 1, vec![inner.max(1)])
    }
}

pub(crate) fn results_column_scroll_left(app: &mut App) {
    app.result_col_scroll = app.result_col_scroll.saturating_sub(1);
}

pub(crate) fn results_column_scroll_right(app: &mut App) {
    if app.columns.is_empty() || app.results_error.is_some() {
        return;
    }
    let inner_h = app.results_area.height.saturating_sub(2) as usize;
    let vrows = inner_h.saturating_sub(2).max(1);
    let col_widths = results_column_widths(app, vrows);
    let inner_w = app.results_area.width.saturating_sub(2).max(1) as usize;
    let (s, e, _) = results_visible_column_span(&col_widths, inner_w, app.result_col_scroll);
    let n = app.columns.len();
    if e < n {
        app.result_col_scroll = (s + 1).min(n.saturating_sub(1));
    }
}

fn row_with_gutters(values: &[String], col_widths: &[usize], sep_style: Style) -> Row<'static> {
    let mut cells: Vec<Cell> = Vec::new();
    for (i, (text, &cw)) in values.iter().zip(col_widths.iter()).enumerate() {
        if i > 0 {
            cells.push(Cell::from(Span::styled("│", sep_style)));
        }
        cells.push(Cell::from(pad_trunc(text, cw)));
    }
    Row::new(cells)
}

fn results_table_constraints(col_widths: &[usize]) -> Vec<Constraint> {
    let mut c = Vec::new();
    for (i, &cw) in col_widths.iter().enumerate() {
        if i > 0 {
            c.push(Constraint::Length(1));
        }
        c.push(Constraint::Length(cw as u16));
    }
    c
}

fn render_results(f: &mut Frame, area: Rect, app: &mut App) {
    let is_active = app.pane == ActivePane::Results;

    if let Some(err) = app.results_error.as_deref() {
        let block = Block::default()
            .borders(Borders::ALL)
            .title("Results — Error (↑↓ scroll, y copy)")
            .border_style(active_style(is_active));
        let scroll_y = app.result_scroll.min(u16::MAX as usize) as u16;
        let p = Paragraph::new(err)
            .style(Style::default().fg(Color::Red))
            .wrap(Wrap { trim: true })
            .scroll((scroll_y, 0));
        f.render_widget(p.block(block), area);
        return;
    }

    if app.columns.is_empty() {
        let block = Block::default()
            .borders(Borders::ALL)
            .title("Results")
            .border_style(active_style(is_active));
        let msg = if app.executing { "Executing..." } else { "No results" };
        let p = Paragraph::new(msg).block(block);
        f.render_widget(p, area);
        return;
    }

    let inner_h = area.height.saturating_sub(2) as usize;
    let visible_row_count = inner_h.saturating_sub(2).max(1);
    let col_widths = results_column_widths(app, visible_row_count);
    let inner_w = area.width.saturating_sub(2).max(1) as usize;
    let (s, e, disp_w) = results_visible_column_span(&col_widths, inner_w, app.result_col_scroll);
    app.result_col_scroll = s;

    let ncols = app.columns.len();
    let title = format!(
        "Results  cols {}–{}/{}  ↑↓ rows  ←→ cols",
        s + 1,
        e,
        ncols
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(active_style(is_active));

    let sep_style = Style::default().fg(Color::DarkGray);

    let header_strings: Vec<String> = app.columns[s..e].to_vec();
    let header = row_with_gutters(&header_strings, &disp_w, sep_style)
        .style(Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD))
        .bottom_margin(1);

    let visible = &app.rows[app.result_scroll..];
    let data_rows: Vec<Row> = visible
        .iter()
        .take(visible_row_count)
        .map(|row| {
            let cells: Vec<String> = (s..e)
                .map(|c| row.get(c).cloned().unwrap_or_default())
                .collect();
            row_with_gutters(&cells, &disp_w, sep_style)
        })
        .collect();

    let widths = results_table_constraints(&disp_w);

    let table = Table::new(data_rows, widths)
        .header(header)
        .column_spacing(0)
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
        Span::styled(
            app.status.message.as_str(),
            if app.results_error.is_some() {
                Style::default().fg(Color::Red)
            } else {
                Style::default().fg(Color::White)
            },
        ),
        Span::raw("  Tab  /:filter  Results:↑↓←→  Ctrl+Q:quit"),
    ]);

    let p = Paragraph::new(text).style(Style::default().bg(Color::DarkGray));
    f.render_widget(p, area);
}
