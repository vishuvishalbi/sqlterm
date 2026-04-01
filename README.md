# sqlterm

A terminal SQL client built with Rust and Ratatui. Connect to PostgreSQL, MySQL, or SQLite and explore your database without leaving the terminal.

```
┌─ Explorer ──┬─ Editor ──────────────────────────────┐
│             │ SELECT * FROM users;                  │
│ ▶ users     │                                       │
│   orders    │                                       │
│   products  ├─ Results ─────────────────────────────┤
│             │ id  │ name   │ email                  │
│             │ 1   │ Alice  │ alice@example.com       │
│             │ 2   │ Bob    │ bob@example.com         │
├─────────────┴────────────────────────────────────────┤
│ [●] sqlite | /tmp/mydb.db  │ 12ms │ 2 rows  Ready   │
└──────────────────────────────────────────────────────┘
```

## Features

- Browse tables in the explorer pane
- Write and execute arbitrary SQL in the editor
- Scrollable results grid with column headers
- Supports PostgreSQL, MySQL, and SQLite
- Vim-friendly keyboard navigation

## Installation

### From source

Requires [Rust](https://rustup.rs) 1.70+.

```bash
git clone <repo>
cd sqlterm
cargo build --release
# Binary is at target/release/sqlterm
```

Optionally install to your PATH:

```bash
cargo install --path .
```

## Usage

```bash
sqlterm <connection-url>
```

### Connection URLs

| Database   | URL format |
|------------|------------|
| SQLite     | `sqlite:///path/to/file.db` |
| SQLite (memory) | `sqlite::memory:` |
| PostgreSQL | `postgres://user:password@host/dbname` |
| MySQL      | `mysql://user:password@host/dbname` |

### Examples

```bash
# SQLite
sqlterm sqlite:///tmp/mydb.db

# PostgreSQL
sqlterm postgres://alice:secret@localhost/myapp

# MySQL
sqlterm mysql://root:password@localhost/myapp
```

## Keyboard Shortcuts

| Key | Action |
|-----|--------|
| `Tab` | Cycle focus: Explorer → Editor → Results |
| `↑` / `↓` (Explorer) | Navigate tables |
| `Enter` (Explorer) | Run `SELECT * FROM <table> LIMIT 100` |
| `Ctrl+Enter` (Editor) | Execute query |
| `↑` / `↓` (Results) | Scroll rows |
| `Ctrl+Q` | Quit |

All standard text editing keys work in the Editor pane (including `Ctrl+Z` to undo).

## Project Structure

```
src/
├── main.rs   — entry point, CLI arg parsing, terminal setup/teardown
├── db.rs     — database layer (connect, schema introspection, query execution)
├── app.rs    — application state, keyboard handling, event loop
└── ui.rs     — Ratatui layout and widget rendering
```

## Tech Stack

- [Ratatui](https://github.com/ratatui/ratatui) — terminal UI framework
- [SQLx](https://github.com/launchbadge/sqlx) — async SQL driver
- [tui-textarea](https://github.com/rhysd/tui-textarea) — editor widget
- [Tokio](https://tokio.rs) — async runtime
