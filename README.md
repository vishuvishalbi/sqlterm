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

### MySQL (recommended): `-h` / `-u` / `-p` / `-d`

Flag mode always uses **MySQL**. The password is assembled inside the program (URL-encoded), so the shell does not interpret characters like `!` or `$`.

```bash
sqlterm -h HOST -d DATABASE [-u USER] [-p PASSWORD]
```

| Flag | Long | Meaning |
|------|------|---------|
| `-h` | `--host` | Hostname or `host:port` (e.g. `db.internal:3307`, or `'[::1]:3306'` for IPv6+port) |
| `-u` | `--user` | User (default: `root`) |
| `-p` | `--password` | Password (optional value; see below) |
| `-d` | `--database` | Database name |

**Note:** `-h` is **host**, not help. Use **`--help`** for usage.

**Passwords and special characters**

Shells (especially bash with history expansion) treat `!` in double-quoted strings and unquoted arguments. Prefer one of:

1. **Prompt (nothing after `-p`)** — password is read from stdin, not the shell:

   ```bash
   sqlterm -h localhost -d myapp -u myuser -p
   # Password:
   ```

2. **Environment variable** (no `!` on the command line):

   ```bash
   export SQLTERM_PASSWORD='my!secret'
   sqlterm -h localhost -d myapp -u myuser
   ```

3. **Password file** (first line only):

   ```bash
   sqlterm -h localhost -d myapp --password-file ~/.config/sqlterm/db.pass
   ```

4. **Single-quoted** password on the command line:

   ```bash
   sqlterm -h localhost -d myapp -p 'my!secret'
   ```

### Connection URLs (PostgreSQL / SQLite / optional MySQL)

You can still pass a single URL instead of flags. Do not mix a URL with `-h`/`-d`.

| Database   | URL format |
|------------|------------|
| SQLite     | `sqlite:///path/to/file.db` |
| SQLite (memory) | `sqlite::memory:` |
| PostgreSQL | `postgres://user:password@host/dbname` |
| MySQL      | `mysql://user:password@host/dbname` |

```bash
sqlterm sqlite:///tmp/mydb.db
sqlterm postgres://alice:secret@localhost/myapp
sqlterm mysql://root:password@localhost/myapp
```

## Examples

```bash
# MySQL with flags (default user root, empty password)
sqlterm -h 127.0.0.1 -d myapp

# MySQL with user and stdin password
sqlterm -h db.example.com -d prod -u app -p

# Help (not -h)
sqlterm --help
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
