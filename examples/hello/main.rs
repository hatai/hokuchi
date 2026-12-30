//! Answers `http://localhost:3000/` with a greeting. Run it with `cargo run --example hello`.

use hokuchi::{App, serve};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = App::new();
    app.get("/", async |c| c.text("Hello, world!"));
    serve(app, "127.0.0.1:3000")?;
    Ok(())
}
