//! A list of books in SQLite, with [sqlx](https://docs.rs/sqlx), which needs Tokio.
//!
//! Run it with `cargo run` in this folder, and open `http://localhost:3000/books/1`.

use hokuchi::{App, AppOptions, Status, serve};
use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::error::Error;

struct State {
    tokio: tokio::runtime::Handle,
    pool: SqlitePool,
}

/// Opens a database in memory. Each connection has its own, so the pool keeps exactly one.
async fn open() -> sqlx::Result<SqlitePool> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect("sqlite::memory:")
        .await?;
    sqlx::raw_sql(
        "CREATE TABLE books (id INTEGER PRIMARY KEY, title TEXT NOT NULL);
         INSERT INTO books (title) VALUES ('Snow Country'), ('Kokoro');",
    )
    .execute(&pool)
    .await?;
    Ok(pool)
}

async fn find_title(pool: SqlitePool, id: i64) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT title FROM books WHERE id = ?")
        .bind(id)
        .fetch_optional(&pool)
        .await
}

fn main() -> Result<(), Box<dyn Error>> {
    // The server of hokuchi has threads of its own, so one thread is enough for the I/O of the database.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let pool = runtime.block_on(open())?;

    let state = State {
        tokio: runtime.handle().clone(),
        pool,
    };
    let mut app: App<State> = App::with_state(state, AppOptions::default());
    app.get("/books/:id", async |mut c| {
        let Ok(id) = c.param("id").unwrap_or_default().parse() else {
            c.status(Status::BAD_REQUEST);
            return c.text("the id is not a number");
        };
        let State { tokio, pool } = c.state();
        // The query runs on the thread of Tokio. The handler waits for it without blocking its own.
        match tokio.spawn(find_title(pool.clone(), id)).await?? {
            Some(title) => c.text(title),
            None => {
                c.status(Status::NOT_FOUND);
                c.text("no such book")
            }
        }
    });
    serve(app, "127.0.0.1:3000")?;
    Ok(())
}
