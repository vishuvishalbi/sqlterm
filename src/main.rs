mod app;
mod db;
mod ui;

use anyhow::{Context, Result};
use clap::Parser;
use std::path::PathBuf;
use crossterm::{
    event::{DisableMouseCapture, EnableMouseCapture, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use tokio::sync::mpsc;

#[derive(Parser, Debug)]
#[command(
    name = "sqlterm",
    version,
    about = "Terminal SQL client (MySQL, PostgreSQL, SQLite)",
    disable_help_flag = true,
    after_help = "MySQL flag mode avoids putting passwords in URLs (shell treats ! and $ specially).\n\
                  • -p alone: read password from stdin (no shell parsing).\n\
                  • Or set SQLTERM_PASSWORD, or use --password-file.\n\
                  • Or quote: -p 'my!pass'\n\
                  Host may include port: -h db.example.com:3307 or -h '[::1]:3306'"
)]
struct Args {
    /// Full connection URL (mutually exclusive with -h/-d flags)
    #[arg(value_name = "URL")]
    url: Option<String>,

    /// Database host (MySQL). With these flags, connection uses MySQL. Port: host:3307 or [::1]:3306
    #[arg(short = 'h', long = "host", value_name = "HOST")]
    host: Option<String>,

    /// Database user (default: root)
    #[arg(short = 'u', long = "user", value_name = "USER")]
    user: Option<String>,

    /// Password: omit value after -p to type it (hides from shell). Else use env SQLTERM_PASSWORD or --password-file
    #[arg(short = 'p', long = "password", value_name = "PASSWORD", num_args = 0..=1)]
    password: Option<Option<String>>,

    /// Read password from file (first line only; trim newline). Overrides -p / SQLTERM_PASSWORD
    #[arg(long = "password-file", value_name = "PATH")]
    password_file: Option<PathBuf>,

    /// Database name
    #[arg(short = 'd', long = "database", value_name = "DB")]
    database: Option<String>,

    /// Print help (`-h` is reserved for `--host`)
    #[arg(long = "help", action = clap::ArgAction::Help)]
    _help: Option<bool>,
}

// Multiple workers so the UI loop never starves the DB task (schema messages must be delivered).
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let args = Args::parse();

    let (url, connection_label, mysql_url_schema) = resolve_connection(&args)?;

    // Register SQLx drivers before any connection attempt
    sqlx::any::install_default_drivers();

    let db_type = db::db_type_from_url(&url);

    // Connect — fail fast before entering TUI
    let pool = db::connect(&url).await.map_err(|e| {
        eprintln!("Connection failed: {}", e);
        e
    })?;

    let (cmd_tx, cmd_rx) = mpsc::channel::<db::DbCommand>(32);
    let (msg_tx, msg_rx) = mpsc::channel::<db::DbMessage>(32);

    let mysql_auto_open_db_picker =
        matches!(db_type, db::DbType::Mysql) && mysql_url_schema.is_none();

    db::spawn_db_task(pool, db_type, mysql_url_schema, cmd_rx, msg_tx);

    let mut app = app::App::new(
        connection_label,
        mysql_auto_open_db_picker,
        cmd_tx,
        msg_rx,
    );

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

/// Schema segment from a `mysql://` URL path, if any (`mysql://h/` → `None`, `mysql://h/app` → `Some("app")`).
fn mysql_schema_from_connect_url(url: &str) -> Option<String> {
    if !url.to_ascii_lowercase().starts_with("mysql") {
        return None;
    }
    let u = url::Url::parse(url).ok()?;
    let path = u.path().trim_start_matches('/').trim_end_matches('/');
    if path.is_empty() {
        None
    } else {
        Some(path.to_string())
    }
}

fn resolve_connection(args: &Args) -> Result<(String, String, Option<String>)> {
    let flag_mode = args.host.is_some()
        || args.user.is_some()
        || args.password.is_some()
        || args.password_file.is_some()
        || args.database.is_some();

    if let Some(url) = &args.url {
        if flag_mode {
            anyhow::bail!("Use either a connection URL or -h/-u/-p/-d flags, not both");
        }
        let label = connection_label(url);
        let mysql_schema = mysql_schema_from_connect_url(url);
        return Ok((url.clone(), label, mysql_schema));
    }

    if !flag_mode {
        anyhow::bail!(
            "Missing connection.\n\
             MySQL with flags — `-d` optional (lists DBs, defaults to first user database):\n\
               sqlterm -h HOST [-d DATABASE] [-u USER] [-p [PASSWORD] | --password-file FILE]\n\
             • -p alone reads password from stdin\n\
             • Or: SQLTERM_PASSWORD='...' sqlterm -h HOST [-d DB]\n\
             Or pass a full URL:\n\
               sqlterm mysql://user:pass@host/\n\
               sqlterm postgres://user:pass@localhost/db\n\
               sqlterm sqlite:///path/to/db.sqlite"
        );
    }

    let host = args
        .host
        .as_deref()
        .context("With flags, -h/--host is required")?;
    let database = args.database.as_deref().unwrap_or("").trim();
    let user = args.user.as_deref().unwrap_or("root");
    let password = resolve_mysql_password(args)?;

    let url = build_mysql_url(host, user, &password, database)?;
    let label = mysql_flag_connection_label(user, host, database);
    let mysql_schema = if database.is_empty() {
        None
    } else {
        Some(database.to_string())
    };
    Ok((url, label, mysql_schema))
}

/// Password for MySQL flag mode: --password-file, then -p / stdin / env.
fn resolve_mysql_password(args: &Args) -> Result<String> {
    if let Some(path) = &args.password_file {
        let s = std::fs::read_to_string(path)
            .with_context(|| format!("reading --password-file {}", path.display()))?;
        return Ok(s.trim_end_matches(['\r', '\n']).to_string());
    }
    match &args.password {
        Some(Some(s)) => Ok(s.clone()),
        Some(None) => read_password_stdin(),
        None => Ok(std::env::var("SQLTERM_PASSWORD").unwrap_or_default()),
    }
}

fn read_password_stdin() -> Result<String> {
    use std::io::{self, BufRead, Write};
    eprint!("Password: ");
    io::stderr().flush().context("flush stderr")?;
    let mut line = String::new();
    io::stdin()
        .lock()
        .read_line(&mut line)
        .context("read password from stdin")?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

/// Split `host`, `host:port`, or `[ipv6]:port` for MySQL URL building.
fn split_host_port(host: &str) -> Result<(&str, Option<u16>)> {
    let host = host.trim();
    if host.starts_with('[') {
        let end = host.find(']').context("invalid IPv6 host: missing ]")?;
        let inner = &host[1..end];
        let tail = &host[end + 1..];
        if tail.is_empty() {
            return Ok((inner, None));
        }
        let port_str = tail.strip_prefix(':').context("invalid IPv6 host: expected :PORT after ]")?;
        let port: u16 = port_str.parse().with_context(|| format!("invalid port {:?}", port_str))?;
        return Ok((inner, Some(port)));
    }
    if let Some((h, p)) = host.rsplit_once(':') {
        if !h.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
            let port: u16 = p.parse().unwrap();
            return Ok((h, Some(port)));
        }
    }
    Ok((host, None))
}

/// Build a MySQL URL with correct percent-encoding for user/password (avoids shell and URL parsing issues).
fn build_mysql_url(host: &str, user: &str, password: &str, database: &str) -> Result<String> {
    let (host, port) = split_host_port(host)?;
    let mut u = url::Url::parse("mysql://placeholder/placeholder")
        .context("internal: base mysql URL")?;
    u.set_host(Some(host)).with_context(|| format!("invalid host {:?}", host))?;
    if let Some(p) = port {
        u.set_port(Some(p)).map_err(|_| anyhow::anyhow!("invalid port"))?;
    }
    u.set_username(user).map_err(|_| anyhow::anyhow!("invalid username"))?;
    if password.is_empty() {
        u.set_password(None).ok();
    } else {
        u.set_password(Some(password))
            .map_err(|_| anyhow::anyhow!("invalid password (encoding)"))?;
    }
    let db = database.trim_start_matches('/').trim_end_matches('/');
    if db.is_empty() {
        u.set_path("/");
    } else {
        u.set_path(&format!("/{db}"));
    }
    Ok(u.to_string())
}

fn mysql_flag_connection_label(user: &str, host: &str, database: &str) -> String {
    let db = database.trim();
    if db.is_empty() {
        format!("mysql | {user}@{host}")
    } else {
        format!("mysql | {user}@{host}/{db}")
    }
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
