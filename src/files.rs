use crate::{
    BodyStream, Conditions, Context, Error, HttpDate, Method, Request, Response, Result, Status,
    content_type::content_type_of, safe_path,
};
use hokuchi_runtime::unblock;
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// How many bytes of a file are in the memory at once. A file up to this size needs only one visit to another
/// thread.
const PIECE_SIZE: u64 = 65_536;

/// Settings for [`Context::files`].
///
/// ```
/// use hokuchi::FileOptions;
///
/// let options = FileOptions {
///     prefix: "/assets".into(),
/// };
/// ```
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FileOptions {
    /// The start of the path that is not a part of the file name. With `/assets`, the path `/assets/app.css`
    /// becomes the file `app.css` in the folder.
    pub prefix: String,
}

/// What a request asks for, without the borrow of the request.
struct Query {
    conditions: Conditions,
    has_body: bool,
    /// The status that the handler has set.
    status: Status,
}

/// An open file, and what the response says about it.
struct Found {
    file: File,
    size: u64,
    modified: Option<SystemTime>,
}

impl<S, V: Default> Context<S, V> {
    /// Sends the file at a path of the operating system.
    ///
    /// The content type depends on the end of the name. The response has an `ETag` and a `Last-Modified`, so a
    /// client that has the file already gets the status 304 without the content. If the file does not
    /// exist, the error has the status 404.
    ///
    /// Another thread reads the file, so other requests go on in the meantime.
    ///
    /// The path can be anywhere. For a path that comes from the client, use [`files`](Self::files).
    ///
    /// ```
    /// use hokuchi::{App, Method, Request, Status};
    /// use hokuchi_runtime::block_on;
    ///
    /// let mut app = App::new();
    /// app.get("/license", async |c| c.file("LICENSE").await);
    ///
    /// let response = block_on(app.request(Request::new(Method::Get, "/license")?))?;
    /// assert_eq!(response.status, Status::OK);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub async fn file(&self, path: impl Into<PathBuf>) -> Result {
        let path = path.into();
        send(self.request(), self.status, move || Ok(path)).await
    }

    /// Sends the file in a folder that the path of the request names.
    ///
    /// It works like [`file`](Self::file). [`safe_path`] turns the path into the one of the file, so no
    /// request can leave the folder. A symbolic link works only if it leads to a file in the same folder.
    ///
    /// ```
    /// use hokuchi::{App, FileOptions, Method, Request, Status};
    /// use hokuchi_runtime::block_on;
    ///
    /// let mut app = App::new();
    /// app.get("/source/*", async |c| {
    ///     let options = FileOptions { prefix: "/source".into() };
    ///     c.files("src", &options).await
    /// });
    ///
    /// let response = block_on(app.request(Request::new(Method::Get, "/source/lib.rs")?))?;
    /// assert_eq!(response.status, Status::OK);
    /// let response = block_on(app.request(Request::new(Method::Get, "/source/..%2FCargo.toml")?))?;
    /// assert_eq!(response.status, Status::NOT_FOUND);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub async fn files(&self, root: impl Into<PathBuf>, options: &FileOptions) -> Result {
        let path = self.request().path().strip_prefix(&*options.prefix);
        let path = path.and_then(safe_path).ok_or_else(not_found)?;
        let root = root.into();
        send(self.request(), self.status, move || resolve(&root, &path)).await
    }
}

fn not_found() -> Error {
    Error::http(Status::NOT_FOUND, "404 Not Found")
}

/// Returns the real path of a file, which is in the folder also after all symbolic links.
fn resolve(root: &Path, path: &str) -> io::Result<PathBuf> {
    // The system would ignore the last `/` or not.
    if path.is_empty() || path.ends_with('/') {
        return Err(io::ErrorKind::IsADirectory.into());
    }
    let real = root.join(path).canonicalize()?;
    if real.starts_with(root.canonicalize()?) {
        Ok(real)
    } else {
        let message = "the file is outside the folder";
        Err(io::Error::new(io::ErrorKind::NotFound, message))
    }
}

async fn send(
    request: &Request,
    status: Status,
    path: impl FnOnce() -> io::Result<PathBuf> + Send + 'static,
) -> Result {
    let query = Query {
        conditions: Conditions::of(request),
        has_body: request.method != Method::Head,
        status,
    };
    let answer = unblock(move || {
        let path = path()?;
        let found = open(&path)?;
        respond(&query, &path.to_string_lossy(), found)
    });
    match answer.await {
        Ok((mut response, rest)) => {
            response.stream = rest.map(|(file, size)| stream(file, size));
            Ok(response)
        }
        Err(error) => Err(match error.kind() {
            io::ErrorKind::NotFound
            | io::ErrorKind::NotADirectory
            | io::ErrorKind::IsADirectory
            | io::ErrorKind::InvalidFilename => not_found(),
            // The log tells why, because the file exists.
            io::ErrorKind::PermissionDenied => not_found().with_cause(error),
            _ => error.into(),
        }),
    }
}

fn open(path: &Path) -> io::Result<Found> {
    // To open a named pipe could wait forever, so this comes first.
    if !path.metadata()?.is_file() {
        return Err(io::ErrorKind::IsADirectory.into());
    }
    // Another file can have this path by now, so the rest comes from the open one.
    let file = File::open(path)?;
    let data = file.metadata()?;
    Ok(Found {
        file,
        size: data.len(),
        modified: data.modified().ok(),
    })
}

/// Creates the response. A large file also comes back, with the size of the content that is still missing.
fn respond(query: &Query, name: &str, found: Found) -> io::Result<(Response, Option<(File, u64)>)> {
    let Found {
        mut file,
        size,
        modified,
    } = found;
    let content_type = content_type_of(name);
    let mut response = Response::with_type(content_type, String::new()).with_status(query.status);
    let mut set = |name: &str, value: &str| {
        let header = response.headers.append(name, value);
        header.expect("no character that a header cannot have");
    };
    set("content-length", &size.to_string());
    let modified = modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    if let Some(time) = modified {
        set("etag", &format!("\"{size:x}-{:x}\"", time.as_nanos()));
        let seconds = i64::try_from(time.as_secs()).ok();
        if let Some(date) = seconds.and_then(|time| HttpDate::from_unix_seconds(time).ok()) {
            set("last-modified", &date.to_string());
        }
    }
    let mut response = query.conditions.apply(response);
    if response.status != query.status {
        return Ok((response, None));
    }
    if size > PIECE_SIZE {
        return Ok((response, query.has_body.then_some((file, size))));
    }
    // Middleware such as `pretty_json` can change the length, so it needs the body for `HEAD` too.
    response.body = read_piece(&mut file, size)?;
    Ok((response, None))
}

/// Reads this many bytes. It fails at the end of the file, because the client expects all of them.
fn read_piece(file: &mut File, size: u64) -> io::Result<Vec<u8>> {
    let size = usize::try_from(size).expect("at most the size of a piece");
    let mut piece = vec![0; size];
    file.read_exact(&mut piece)?;
    Ok(piece)
}

fn stream(mut file: File, mut size: u64) -> BodyStream {
    BodyStream::new(async move |mut out| {
        while size > 0 {
            let count = size.min(PIECE_SIZE);
            let piece;
            (file, piece) = unblock(move || {
                let piece = read_piece(&mut file, count);
                (file, piece)
            })
            .await;
            out.write(piece?).await?;
            size -= count;
        }
        Ok(())
    })
}
