use crate::{
    Error, FieldLimits, Fields, FromJson, Problem, Request, Status, ToJson, context::param_of,
    from_json, json::json_members, router::Param, write_json_object,
};
use std::fmt;

/// Reads the input of a request into typed values, and remembers what is wrong with it.
///
/// [`Context::valid`](crate::Context::valid) creates it. Each method returns `None` if the value is missing or
/// wrong. So read all values before you use `?`, and the client learns about every wrong one at once.
#[derive(Debug)]
pub struct Input<'a> {
    request: &'a Request,
    params: &'a [Param],
    pub(crate) errors: Vec<InvalidInput>,
    /// `None` until a method reads the form, and `Some(None)` if the body has none.
    form: Option<Option<Fields<'a>>>,
    /// The same for the JSON object in the body.
    members: Option<Option<Members<'a>>>,
}

/// The names of the members of a JSON object, and the text of each value.
type Members<'a> = Vec<(String, &'a [u8])>;

/// A part of a request that has input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputSource {
    /// The parameters of the path and of the host name.
    Path,
    /// The query.
    Query,
    /// The headers.
    Header,
    /// The form in the body.
    Form,
    /// The JSON object in the body.
    Json,
}

/// A value of a request that is missing or wrong.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InvalidInput {
    /// Where the value should be.
    pub source: InputSource,
    /// The name of the value. It is empty if the whole body is wrong.
    pub name: String,
    /// What the server expected, such as `true or false`.
    pub expected: String,
}

impl<'a> Input<'a> {
    pub(crate) fn new(request: &'a Request, params: &'a [Param]) -> Self {
        Self {
            request,
            params,
            errors: Vec::new(),
            form: None,
            members: None,
        }
    }

    /// Reads a parameter of the path or of the host name, as
    /// [`Context::param`](crate::Context::param) does.
    pub fn param<T: FromText>(&mut self, name: &str) -> Option<T> {
        let text = param_of(self.request, self.params, name);
        self.check(InputSource::Path, name, value_of(text.as_deref()))
    }

    /// Reads the first query parameter with this name.
    pub fn query<T: FromText>(&mut self, name: &str) -> Option<T> {
        let text = self.request.query(name);
        self.check(InputSource::Query, name, value_of(text.as_deref()))
    }

    /// Reads the first header with this name. A value that is not UTF-8 is wrong.
    pub fn header<T: FromText>(&mut self, name: &str) -> Option<T> {
        let value = match self.request.headers.get(name).map(str::from_utf8) {
            Some(Ok(text)) => value_of(Some(text)),
            Some(Err(_)) => None,
            None => value_of(None),
        };
        self.check(InputSource::Header, name, value)
    }

    /// Reads the first field with this name of the form in the body, with the limits of
    /// [`FieldLimits::default`]. [`Request::form`] describes the format.
    pub fn form<T: FromText>(&mut self, name: &str) -> Option<T> {
        if self.form.is_none() {
            let form = self.request.form(FieldLimits::default()).ok();
            self.form =
                Some(self.check_body(InputSource::Form, "a URL-encoded form in UTF-8", form));
        }
        let form = self.form.as_ref()?.as_ref()?;
        let value = value_of(form.get(name));
        self.check(InputSource::Form, name, value)
    }

    /// Reads a member of the JSON object in the body. [`FromText::missing`] decides if it can be missing.
    ///
    /// For a type without [`FromText`], such as a list or a struct, use [`json_as`](Self::json_as).
    pub fn json<T: FromText + FromJson>(&mut self, name: &str) -> Option<T> {
        self.member(name, &T::expected(), <T as FromText>::missing())
    }

    /// Does the same as [`json`](Self::json), and describes the right values to the client with `expected`.
    /// A missing member counts as `null`.
    ///
    /// ```
    /// use hokuchi::{App, Input, json_object};
    ///
    /// struct Address {
    ///     city: String,
    /// }
    ///
    /// json_object!(Address { city });
    ///
    /// fn read(input: &mut Input<'_>) -> Option<(String, Address)> {
    ///     let name = input.json("name");
    ///     let address = input.json_as("address", "an address with a city");
    ///     Some((name?, address?))
    /// }
    ///
    /// let mut app = App::new();
    /// app.post("/users", async |c| {
    ///     let (name, address) = c.valid(read)?;
    ///     c.text(format!("{name} lives in {}", address.city))
    /// });
    /// ```
    pub fn json_as<T: FromJson>(&mut self, name: &str, expected: &str) -> Option<T> {
        self.member(name, expected, from_json("null").ok())
    }

    /// Reads a member of the JSON object in the body, or returns `missing` if the object does not have it.
    fn member<T: FromJson>(&mut self, name: &str, expected: &str, missing: Option<T>) -> Option<T> {
        if self.members.is_none() {
            let members = json_members(&self.request.body).ok();
            self.members = Some(self.check_body(InputSource::Json, "a JSON object", members));
        }
        let members = self.members.as_ref()?.as_ref()?;
        let mut values = members.iter().filter(|member| member.0 == name);
        let value = match (values.next(), values.next()) {
            (None, _) => missing,
            (Some(member), None) => from_json(member.1).ok(),
            // Two programs can choose different ones of two members with the same name.
            _ => None,
        };
        if value.is_none() {
            self.refuse(InputSource::Json, name, expected);
        }
        value
    }

    /// Refuses the request, for a rule that the type of a value does not have.
    ///
    /// ```
    /// use hokuchi::{App, InputSource};
    ///
    /// let mut app = App::new();
    /// app.get("/posts", async |c| {
    ///     let limit = c.valid(|input| {
    ///         let limit = input.query::<u32>("limit")?;
    ///         if limit > 100 {
    ///             input.refuse(InputSource::Query, "limit", "at most 100");
    ///         }
    ///         Some(limit)
    ///     })?;
    ///     c.text(format!("{limit} posts"))
    /// });
    /// ```
    pub fn refuse(&mut self, source: InputSource, name: &str, expected: &str) {
        self.errors.push(InvalidInput {
            source,
            name: name.into(),
            expected: expected.into(),
        });
    }

    fn check<T: FromText>(
        &mut self,
        source: InputSource,
        name: &str,
        value: Option<T>,
    ) -> Option<T> {
        if value.is_none() {
            self.refuse(source, name, &T::expected());
        }
        value
    }

    fn check_body<T>(&mut self, source: InputSource, expected: &str, body: Option<T>) -> Option<T> {
        if body.is_none() {
            self.refuse(source, "", expected);
        }
        body
    }
}

fn value_of<T: FromText>(text: Option<&str>) -> Option<T> {
    text.map_or_else(T::missing, T::from_text)
}

/// Returns the error with the status 400 that names every wrong value.
pub(crate) fn invalid_input(errors: &[InvalidInput]) -> Error {
    let mut detail = "Invalid input".to_owned();
    for (index, error) in errors.iter().enumerate() {
        detail += if index == 0 { ": " } else { ", " };
        detail += &error.to_string();
    }
    Problem::new(Status::BAD_REQUEST, detail)
        .with("errors", errors)
        .into_error()
}

impl InputSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Path => "path",
            Self::Query => "query",
            Self::Header => "header",
            Self::Form => "form",
            Self::Json => "json",
        }
    }
}

/// Writes a text such as `query page: expected an integer from 0 to 255`.
impl fmt::Display for InvalidInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.source.as_str())?;
        if !self.name.is_empty() {
            write!(f, " {}", self.name)?;
        }
        write!(f, ": expected {}", self.expected)
    }
}

/// Writes an object such as `{"in":"query","name":"page","expected":"an integer from 0 to 255"}`.
impl ToJson for InvalidInput {
    fn write_json(&self, out: &mut String) {
        let source = self.source.as_str();
        write_json_object(
            &[
                ("in", &source),
                ("name", &self.name),
                ("expected", &self.expected),
            ],
            out,
        );
    }
}

/// A type that [`Input`] can read from a text.
///
/// `bool`, `String`, `f64` and the integers have it. An `Option` of them is for a value that can be missing.
///
/// ```
/// use hokuchi::FromText;
///
/// enum Order {
///     Newest,
///     Oldest,
/// }
///
/// impl FromText for Order {
///     fn expected() -> String {
///         "newest or oldest".into()
///     }
///
///     fn from_text(text: &str) -> Option<Self> {
///         match text {
///             "newest" => Some(Self::Newest),
///             "oldest" => Some(Self::Oldest),
///             _ => None,
///         }
///     }
/// }
/// ```
pub trait FromText: Sized {
    /// Describes the values that the type accepts. The client sees this text after the word "expected".
    fn expected() -> String;

    /// Reads the value, or returns `None` if the text is wrong.
    fn from_text(text: &str) -> Option<Self>;

    /// Returns the value for a request that does not have it. `None` means that it is required.
    fn missing() -> Option<Self> {
        None
    }
}

/// Only `true` and `false` are right.
impl FromText for bool {
    fn expected() -> String {
        "true or false".into()
    }

    fn from_text(text: &str) -> Option<Self> {
        match text {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }
}

impl FromText for String {
    fn expected() -> String {
        "a text".into()
    }

    fn from_text(text: &str) -> Option<Self> {
        Some(text.into())
    }
}

/// A missing value is `None`. So is an empty one that `T` refuses, because a form sends that for an input
/// without a value.
impl<T: FromText> FromText for Option<T> {
    fn expected() -> String {
        T::expected()
    }

    fn from_text(text: &str) -> Option<Self> {
        match T::from_text(text) {
            None if text.is_empty() => Some(None),
            None => None,
            value => Some(value),
        }
    }

    fn missing() -> Option<Self> {
        Some(None)
    }
}

/// The text has the format of a JSON number.
impl FromText for f64 {
    fn expected() -> String {
        "a number".into()
    }

    fn from_text(text: &str) -> Option<Self> {
        // JSON allows blanks around a number.
        (text.trim() == text).then(|| from_json(text).ok())?
    }
}

macro_rules! integers_from_text {
    ($($integer:ty)*) => {$(
        /// The text has only digits, and a `-` before them if the number is negative.
        impl FromText for $integer {
            fn expected() -> String {
                format!("an integer from {} to {}", Self::MIN, Self::MAX)
            }

            fn from_text(text: &str) -> Option<Self> {
                // `parse` allows a `+`, which a query decodes from `%2B`.
                (!text.starts_with('+')).then(|| text.parse().ok())?
            }
        }
    )*};
}

integers_from_text!(i8 i16 i32 i64 isize u8 u16 u32 u64 usize);
