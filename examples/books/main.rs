//! A small REST API for a list of books. Run it with `cargo run --example books`, and open
//! `http://localhost:3000/api/books`.

use raden::{App, Status, serve};

const TITLES: [&str; 3] = ["Snow Country", "Kokoro", "The Pillow Book"];

fn book_json(index: usize) -> String {
    format!(r#"{{"id":{},"title":"{}"}}"#, index + 1, TITLES[index])
}

fn books() -> App {
    let mut books = App::new();
    books.get("/", async |c| {
        let list: Vec<_> = (0..TITLES.len()).map(book_json).collect();
        c.json(format!("[{}]", list.join(",")))
    });
    books.get("/:id", async |mut c| {
        // An error goes to the handler of `on_error`.
        let id: usize = c.param("id").unwrap_or_default().parse()?;
        if id == 0 || id > TITLES.len() {
            c.status(Status::NOT_FOUND);
            return c.json(r#"{"error":"no such book"}"#);
        }
        c.json(book_json(id - 1))
    });
    // The only errors of these handlers come from an `id` that is not a number.
    books.on_error(async |_error, mut c| {
        c.status(Status::BAD_REQUEST);
        c.json(r#"{"error":"the id must be a number"}"#)
    });
    books
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = App::new();
    // This middleware runs for every request, and changes the response on its way back.
    app.middleware("*", async |c, next| {
        let mut response = next.run(c).await;
        response.headers.set("x-content-type-options", "nosniff")?;
        Ok(response)
    });
    app.route("/api/books", books());
    app.not_found(async |c| c.json(r#"{"error":"not found"}"#));
    serve(app, "127.0.0.1:3000")?;
    Ok(())
}
