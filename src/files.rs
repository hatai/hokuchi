use crate::{
    BodyStream, CacheControl, Conditions, Context, Error, HttpDate, Method, Request, Response,
    Result, Status, attachment,
    byte_ranges::find_ranges,
    content_type::content_type_of,
    safe_path,
    trailing_slash::{redirect_to, with_query},
};
use hokuchi_runtime::unblock;
use std::{
    collections::VecDeque,
    fmt::Write as _,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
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
///     ..FileOptions::default()
/// };
/// ```
#[derive(Clone, Debug, Default)]
pub struct FileOptions {
    /// The start of the path that is not a part of the file name. With `/assets`, the path `/assets/app.css`
    /// becomes the file `app.css` in the folder.
    pub prefix: String,
    /// Whether a path that names no file gets the file `index.html` of the folder, with the status 200. A
    /// single-page app needs that, because its own router knows the path.
    ///
    /// A path whose last part has a dot, such as `/app.js`, still gets the status 404. A browser could not use
    /// a page as a script.
    pub single_page: bool,
    /// Returns the header `Cache-Control` for a file. It gets the path in the folder, such as `css/app.css`, or
    /// `index.html` for `/`. Only a response with the status 200, 206 or 304 has the header.
    pub cache: Option<fn(&str) -> CacheControl>,
}

/// A file that the response can have. The first one that exists wins.
struct Choice {
    path: PathBuf,
    /// The folder that the file must not leave, also not through a symbolic link.
    root: Option<PathBuf>,
    /// Whether the client only gets the path with a `/` at the end, so that the links in the page work.
    is_redirect: bool,
    /// A header for a success.
    header: Option<(&'static str, String)>,
}

/// What a request asks for, without the borrow of the request.
struct Query {
    conditions: Conditions,
    has_body: bool,
    /// The header `Range`, if it counts.
    range: Option<Vec<u8>>,
    /// The parts of the file are only useful if the file still has this tag.
    if_range: Vec<Vec<u8>>,
    /// The status that the handler has set.
    status: Status,
}

/// An open file, and what the response says about it.
struct Found {
    choice: Choice,
    file: File,
    size: u64,
    modified: Option<SystemTime>,
}

/// A part of the file that the client gets, and the text after it.
struct Section {
    range: Range<u64>,
    tail: String,
}

/// The rest of the body.
struct Rest {
    file: File,
    sections: VecDeque<Section>,
}

impl<S, V: Default> Context<S, V> {
    /// Sends the file at a path of the operating system.
    ///
    /// The content type depends on the end of the name. The response has an `ETag` and a `Last-Modified`, so a
    /// client that has the file already gets the status 304 without the content. A file whose time is before
    /// 1970 has neither. If the file does not exist, the error has the status 404. A client can ask for some
    /// parts of the file with `Range`, for example to go on with a download.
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
        send(self.request(), self.status, vec![Choice::new(path)]).await
    }

    /// Sends the file at a path of the operating system, and the browser saves it with this name.
    ///
    /// It works like [`file`](Self::file), and [`attachment`] makes any name safe.
    ///
    /// ```
    /// use hokuchi::{App, Method, Request};
    /// use hokuchi_runtime::block_on;
    ///
    /// let mut app = App::new();
    /// app.get("/license", async |c| c.download("LICENSE", "license.txt").await);
    ///
    /// let response = block_on(app.request(Request::new(Method::Get, "/license")?))?;
    /// assert_eq!(
    ///     response.headers.get("content-disposition"),
    ///     Some(&b"attachment; filename=\"license.txt\""[..]),
    /// );
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub async fn download(&self, path: impl Into<PathBuf>, name: &str) -> Result {
        let mut choice = Choice::new(path);
        choice.header = Some(("content-disposition", attachment(name)));
        send(self.request(), self.status, vec![choice]).await
    }

    /// Sends the file in a folder that the path of the request names.
    ///
    /// It works like [`file`](Self::file). [`safe_path`] turns the path into the one of the file, so no
    /// request can leave the folder. A symbolic link works only if it leads to a file in the same folder.
    ///
    /// For a folder with a file `index.html`, a path that ends with `/` gets that file. A path without the `/`
    /// gets a redirect to the one with it.
    ///
    /// ```
    /// use hokuchi::{App, FileOptions, Method, Request, Status};
    /// use hokuchi_runtime::block_on;
    ///
    /// let mut app = App::new();
    /// app.get("/source/*", async |c| {
    ///     let options = FileOptions { prefix: "/source".into(), ..FileOptions::default() };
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
        let path = self.request().path();
        let name = path.strip_prefix(options.prefix.trim_end_matches('/'));
        let is_folder = path.ends_with('/');
        // Without a `/`, the path is that of the folder itself.
        let name = name.map(|name| if name.is_empty() { "/" } else { name });
        let name = name.and_then(safe_path).ok_or_else(not_found)?;
        let root = root.into();
        let choice = |name: &str| Choice {
            root: Some(root.clone()),
            header: options
                .cache
                .map(|cache| ("cache-control", cache(name).to_string()))
                .filter(|(_, text)| !text.is_empty()),
            ..Choice::new(name)
        };
        let mut choices = Vec::new();
        if !is_folder && !name.is_empty() {
            choices.push(choice(&name));
        }
        // A redirect cannot lead to another host, because `safe_path` refuses `//host`.
        let slash = if is_folder || name.is_empty() {
            ""
        } else {
            "/"
        };
        choices.push(Choice {
            is_redirect: !is_folder,
            ..choice(&format!("{name}{slash}index.html"))
        });
        let last = name.trim_end_matches('/').rsplit('/').next();
        if options.single_page && !last.unwrap_or_default().contains('.') {
            choices.push(choice("index.html"));
        }
        send(self.request(), self.status, choices).await
    }
}

fn not_found() -> Error {
    Error::http(Status::NOT_FOUND, "404 Not Found")
}

/// Whether the client has asked for a file that cannot exist.
fn is_missing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound
            | io::ErrorKind::NotADirectory
            | io::ErrorKind::IsADirectory
            | io::ErrorKind::InvalidFilename
    )
}

impl Choice {
    fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            root: None,
            is_redirect: false,
            header: None,
        }
    }

    fn open(self) -> io::Result<Found> {
        let real = match &self.root {
            Some(root) => &resolve(root, &self.path)?,
            None => &self.path,
        };
        // To open a named pipe could wait forever, so this comes first.
        if !real.metadata()?.is_file() {
            return Err(io::ErrorKind::IsADirectory.into());
        }
        // Another file can have this path by now, so the rest comes from the open one.
        let file = File::open(real)?;
        let data = file.metadata()?;
        Ok(Found {
            file,
            size: data.len(),
            modified: data.modified().ok(),
            choice: self,
        })
    }
}

/// Opens the first file that exists.
fn open(choices: Vec<Choice>) -> io::Result<Found> {
    for choice in choices {
        match choice.open() {
            Err(error) if is_missing(&error) => {}
            result => return result,
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

/// Returns the real path of a file, which is in the folder also after all symbolic links.
fn resolve(root: &Path, path: &Path) -> io::Result<PathBuf> {
    let real = root.join(path).canonicalize()?;
    if real.starts_with(root.canonicalize()?) {
        Ok(real)
    } else {
        let message = "the file is outside the folder";
        Err(io::Error::new(io::ErrorKind::NotFound, message))
    }
}

async fn send(request: &Request, status: Status, choices: Vec<Choice>) -> Result {
    // Two of these headers are an error of the client, and it then gets the whole file. Only GET knows them.
    let mut ranges = request.headers.get_all("range");
    let range = ranges.next().filter(|_| ranges.next().is_none());
    let range = range.filter(|_| request.method == Method::Get);
    let query = Query {
        conditions: Conditions::of(request),
        has_body: request.method != Method::Head,
        range: range.map(<[u8]>::to_vec),
        if_range: request
            .headers
            .get_all("if-range")
            .map(<[u8]>::to_vec)
            .collect(),
        status,
    };
    let answer = unblock(move || {
        let found = open(choices)?;
        if found.choice.is_redirect {
            return Ok(None);
        }
        respond(&query, found).map(Some)
    });
    match answer.await {
        Ok(Some((mut response, rest))) => {
            response.stream = rest.map(stream);
            Ok(response)
        }
        Ok(None) => redirect_to(&with_query(format!("{}/", request.path()), request)),
        Err(error) if is_missing(&error) => Err(not_found()),
        // The log tells why, because the file may exist: the server cannot read it, or a folder of its path.
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            Err(not_found().with_cause(error))
        }
        Err(error) => Err(error.into()),
    }
}

/// Creates the response. The rest of a large body also comes back.
fn respond(query: &Query, found: Found) -> io::Result<(Response, Option<Rest>)> {
    let Found {
        choice,
        file,
        size,
        modified,
    } = found;
    let content_type = content_type_of(&choice.path.to_string_lossy());
    let mut response = Response::with_type(content_type, String::new()).with_status(query.status);
    let mut tag = format!("{size:x}");
    let modified = modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    if let Some(time) = modified {
        let _ = write!(tag, "-{:x}", time.as_nanos());
        set(&mut response, "etag", &format!("\"{tag}\""));
        let seconds = i64::try_from(time.as_secs()).ok();
        if let Some(date) = seconds.and_then(|time| HttpDate::from_unix_seconds(time).ok()) {
            set(&mut response, "last-modified", &date.to_string());
        }
    }
    // A client must not keep the page of an error, but it must always save a download.
    if let Some((name, value)) = &choice.header
        && (query.status == Status::OK || *name != "cache-control")
    {
        set(&mut response, name, value);
    }
    let mut response = query.conditions.apply(response);
    if response.status != query.status {
        return Ok((response, None));
    }
    let whole = Section {
        range: 0..size,
        tail: String::new(),
    };
    let mut sections = VecDeque::from([whole]);
    if response.status == Status::OK {
        set(&mut response, "accept-ranges", "bytes");
        if let Some(ranges) = query.ranges(&response, size) {
            if ranges.is_empty() {
                let mut response = Response::text("416 Range Not Satisfiable");
                set(&mut response, "content-range", &format!("bytes */{size}"));
                return Ok((response.with_status(Status::RANGE_NOT_SATISFIABLE), None));
            }
            // The tag has the time of the last change, so the file cannot contain it by accident.
            sections = select(&mut response, &ranges, size, &format!("hokuchi-{tag}"));
        }
    }
    let length =
        |section: &Section| section.range.end - section.range.start + section.tail.len() as u64;
    let length = response.body.len() as u64 + sections.iter().map(length).sum::<u64>();
    set(&mut response, "content-length", &length.to_string());
    let mut rest = Rest { file, sections };
    if length > PIECE_SIZE {
        return Ok((response, query.has_body.then_some(rest)));
    }
    // Middleware such as `pretty_json` can change the length, so it needs the body for `HEAD` too.
    rest.read_piece(&mut response.body)?;
    Ok((response, None))
}

fn set(response: &mut Response, name: &str, value: &str) {
    let header = response.headers.set(name, value);
    header.expect("no character that a header cannot have");
}

impl Query {
    /// Returns the parts that the client asks for. `None` stands for the whole file.
    fn ranges(&self, response: &Response, size: u64) -> Option<Vec<Range<u64>>> {
        let etag = response.headers.get("etag");
        // A date never counts, because a file can change twice in one second.
        let is_same = self.if_range.iter().all(|tag| Some(&**tag) == etag);
        let header = self.range.as_ref().filter(|_| is_same)?;
        // Several parts need a text that the file does not contain, and it comes from the tag.
        find_ranges(header, size).filter(|ranges| ranges.len() < 2 || etag.is_some())
    }
}

/// Changes the response so that the client gets only these parts of the file. The body becomes the text before
/// the first one.
fn select(
    response: &mut Response,
    ranges: &[Range<u64>],
    size: u64,
    boundary: &str,
) -> VecDeque<Section> {
    response.status = Status::PARTIAL_CONTENT;
    let content_range =
        |range: &Range<u64>| format!("bytes {}-{}/{size}", range.start, range.end - 1);
    if let [range] = ranges {
        set(response, "content-range", &content_range(range));
        let tail = String::new();
        return VecDeque::from([Section {
            range: range.clone(),
            tail,
        }]);
    }
    let content_type = response.headers.get("content-type").unwrap_or_default();
    let content_type = String::from_utf8_lossy(content_type).into_owned();
    set(
        response,
        "content-type",
        &format!("multipart/byteranges; boundary={boundary}"),
    );
    let mut heads = ranges.iter().map(|range| {
        let range = content_range(range);
        format!("--{boundary}\r\ncontent-type: {content_type}\r\ncontent-range: {range}\r\n\r\n")
    });
    response.body = heads.next().unwrap_or_default().into_bytes();
    let sections = ranges.iter().map(|range| Section {
        range: range.clone(),
        tail: format!(
            "\r\n{}",
            heads
                .next()
                .unwrap_or_else(|| format!("--{boundary}--\r\n"))
        ),
    });
    sections.collect()
}

impl Rest {
    /// Adds up to [`PIECE_SIZE`] bytes of the file, and the text between its parts. It fails at the end of the file, because the client
    /// expects all of them.
    fn read_piece(&mut self, piece: &mut Vec<u8>) -> io::Result<()> {
        let mut room = PIECE_SIZE;
        while room > 0
            && let Some(section) = self.sections.front_mut()
        {
            let range = &mut section.range;
            let count = (range.end - range.start).min(room);
            self.file.seek(SeekFrom::Start(range.start))?;
            let start = piece.len();
            piece.resize(start + count as usize, 0);
            self.file.read_exact(&mut piece[start..])?;
            room -= count;
            range.start += count;
            if range.is_empty() {
                piece.extend_from_slice(section.tail.as_bytes());
                self.sections.pop_front();
            }
        }
        Ok(())
    }
}

fn stream(mut rest: Rest) -> BodyStream {
    BodyStream::new(async move |mut out| {
        while !rest.sections.is_empty() {
            let piece;
            (rest, piece) = unblock(move || {
                let mut piece = Vec::new();
                let result = rest.read_piece(&mut piece);
                (rest, result.map(|()| piece))
            })
            .await;
            out.write(piece?).await?;
        }
        Ok(())
    })
}
