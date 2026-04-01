mod app;
mod db;
mod ui;

use anyhow::Result;
use crossterm::{
    event::{DisableMouseCapture, EnableMouseCapture, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use tokio::sync::mpsc;

#[tokio::main]
async fn main() -> Result<()> {
    let url = std::env::args().nth(1).unwrap_or_else(|| {
        eprintln!("Usage: sqlterm <connection-url>");
        eprintln!("  e.g. sqlterm sqlite:///path/to/db.sqlite");
        eprintln!("  e.g. sqlterm postgres://user:pass@localhost/mydb");
        std::process::exit(1);
    });

    // Register SQLx drivers before any connection attempt
    sqlx::any::install_default_drivers();

    let db_type = db::db_type_from_url(&url);

    // Connect — fail fast before entering TUI
    let pool = db::connect(&url).await.map_err(|e| {
        eprintln!("Connection failed: {}", e);
        e
    })?;

    let connection_label = connection_label(&url);

    let (cmd_tx, cmd_rx) = mpsc::channel::<db::DbCommand>(32);
    let (msg_tx, msg_rx) = mpsc::channel::<db::DbMessage>(32);

    db::spawn_db_task(pool, db_type, cmd_rx, msg_tx);

    let mut app = app::App::new(connection_label, cmd_tx, msg_rx);

    // Set up terminal
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    // Enable keyboard enhancement so Ctrl+Enter is distinguishable from Enter.
    // Best-effort: not all terminals support this; ignore failure.
    let _ = execute!(stdout, PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES));
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // Run — restore terminal even on error
    let result = app.run(&mut terminal).await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), PopKeyboardEnhancementFlags, DisableMouseCapture, LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    result
}

fn connection_label(url: &str) -> String {
    // Strip password from URL for display
    // postgres://user:PASS@host/db → postgres | user@host/db
    if let Some(at) = url.rfind('@') {
        let scheme_end = url.find("://").map(|i| i + 3).unwrap_or(0);
        let user_part = &url[scheme_end..at];
        let user = user_part.split(':').next().unwrap_or(user_part);
        let rest = &url[at + 1..];
        let scheme = url.find("://").map(|i| &url[..i]).unwrap_or(url);
        format!("{} | {}@{}", scheme, user, rest)
    } else {
        url.to_string()
    }
}
