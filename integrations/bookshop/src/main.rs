//! A small bookshop with [serde](https://serde.rs) for JSON, [garde](https://docs.rs/garde) for the rules of
//! the input, [askama](https://askama.rs) for HTML, and [anyhow](https://docs.rs/anyhow) for errors.
//!
//! Run it with `cargo run` in this folder, and open `http://localhost:3000/books/1`.

use anyhow::Context as _;
use askama::Template;
use garde::Validate;
use hokuchi::{App, AppOptions, Context, Error, Input, InputSource, Request, Status, serve};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::sync::Mutex;

type Shop = Mutex<Vec<Book>>;

#[derive(Clone, Deserialize, Serialize, Template, Validate)]
#[serde(deny_unknown_fields)]
#[template(path = "book.html")]
struct Book {
    #[garde(length(min = 1, max = 100))]
    title: String,
    #[garde(range(min = 1))]
    page_count: u32,
    #[garde(length(max = 5), inner(length(min = 1)))]
    #[serde(default)]
    tags: Vec<String>,
}

/// Reads the whole JSON body with serde. For a wrong one, the client learns which field serde refused.
fn json_body<T: DeserializeOwned>(input: &mut Input<'_>, request: &Request) -> Option<T> {
    let mut json = serde_json::Deserializer::from_slice(&request.body);
    let (name, error) = match serde_path_to_error::deserialize(&mut json) {
        Ok(value) => match json.end() {
            Ok(()) => return Some(value),
            Err(error) => (String::new(), error),
        },
        Err(error) => (error.path().to_string(), error.into_inner()),
    };
    // Many messages of serde end like `invalid type: string "7", expected u32 at line 1 column 9`.
    let message = error.to_string();
    // A syntax error starts with `expected`. The word can also be a part of `unexpected`.
    let part = message.rsplit_once(", expected ").map(|(_, part)| part);
    let expected = match part.or(message.strip_prefix("expected ")) {
        Some(part) => part.to_owned(),
        None => format!("other JSON ({message})"),
    };
    // A path of `.` means the whole body.
    let name = if name == "." { "" } else { &name };
    input.refuse(InputSource::Json, name, &expected);
    None
}

/// Reads a JSON body and checks the rules of its type.
fn valid_body<T>(input: &mut Input<'_>, request: &Request) -> Option<T>
where
    T: DeserializeOwned + Validate<Context: Default>,
{
    let value: T = json_body(input, request)?;
    if let Err(report) = value.validate() {
        for (path, error) in report.iter() {
            let expected = format!("another value ({})", error.message());
            input.refuse(InputSource::Json, &path.to_string(), &expected);
        }
    }
    Some(value)
}

/// Stands for code of yours that does not know hokuchi.
fn find_book(shop: &Shop, id: usize) -> anyhow::Result<Option<Book>> {
    let books = shop.lock().ok().context("another request panicked")?;
    anyhow::ensure!(id != 13, "book {id} is damaged");
    Ok(books.get(id.wrapping_sub(1)).cloned())
}

async fn show_book(c: Context<Shop>) -> hokuchi::Result {
    let id = c.valid(|input| input.param("id"))?;
    let book = find_book(c.state(), id)
        .with_context(|| format!("cannot read book {id}"))
        .map_err(Error::new)?;
    let Some(book) = book else {
        return Err(Error::http(Status::NOT_FOUND, "No such book"));
    };
    c.html(book.render()?)
}

async fn add_book(mut c: Context<Shop>) -> hokuchi::Result {
    let book: Book = c.valid(|input| valid_body(input, c.request()))?;
    let answer = serde_json::to_string(&book)?;
    c.state()
        .lock()
        .map_err(|_| Error::new("another request panicked"))?
        .push(book);
    c.status(Status::CREATED);
    c.json_text(answer)
}

fn main() -> std::io::Result<()> {
    let book = Book {
        title: "Cooking & Baking".into(),
        page_count: 120,
        tags: vec!["food".into()],
    };
    let mut app: App<Shop> = App::with_state(Mutex::new(vec![book]), AppOptions::default());
    app.get("/books/:id", show_book);
    app.post("/books", add_book);
    serve(app, "127.0.0.1:3000")
}
