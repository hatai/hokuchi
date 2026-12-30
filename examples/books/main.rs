//! A small REST API for a list of books. Run it with `cargo run --example books`, and open
//! `http://localhost:3000/api/books`.

use hokuchi::{App, Context, Status, json_object, serve};

const TITLES: [&str; 3] = ["Snow Country", "Kokoro", "The Pillow Book"];

struct Book {
    id: usize,
    title: String,
}

json_object!(Book { id, title });

struct Failure {
    error: String,
}

json_object!(Failure { error });

fn book(index: usize) -> Book {
    Book {
        id: index + 1,
        title: TITLES[index].into(),
    }
}

fn failure(mut c: Context, status: Status, error: &str) -> hokuchi::Result {
    c.status(status);
    c.json(&Failure {
        error: error.into(),
    })
}

fn books() -> App {
    let mut books = App::new();
    books.get("/", async |c| {
        let list: Vec<_> = (0..TITLES.len()).map(book).collect();
        c.json(&list)
    });
    books.get("/:id", async |c| {
        // An error goes to the handler of `on_error`.
        let id: usize = c.param("id").unwrap_or_default().parse()?;
        if id == 0 || id > TITLES.len() {
            return failure(c, Status::NOT_FOUND, "no such book");
        }
        c.json(&book(id - 1))
    });
    // The only errors of these handlers come from an `id` that is not a number.
    books.on_error(async |_error, c| failure(c, Status::BAD_REQUEST, "the id must be a number"));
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
    app.not_found(async |c| failure(c, Status::NOT_FOUND, "not found"));
    serve(app, "127.0.0.1:3000")?;
    Ok(())
}
