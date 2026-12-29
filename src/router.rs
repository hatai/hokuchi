use crate::{Method, percent::decode};
use std::{borrow::Cow, error::Error, fmt, sync::Arc};

/// Finds the handler for a method and a path.
///
/// A pattern is a path whose segments are text, `:name` for a parameter, or `*` for any text. A
/// parameter and a `*` match one segment that is not empty. A `*` at the end also matches any
/// number of segments, including none. When several routes match, the first one that was added wins.
///
/// Parameters at the end can be optional, such as `/posts/:id?`. The route then also matches the path
/// without their segments. A parameter without a segment has no value.
///
/// ```
/// use raden::{Method, Router};
///
/// let mut router = Router::new();
/// router.add(Method::Get, "/users/:id", "user")?;
/// router.add(None, "/*", "fallback")?;
///
/// let found = router.find(Method::Get, "/users/42").expect("a route");
/// assert_eq!(*found.handler, "user");
/// assert_eq!(found.param("id").as_deref(), Some("42"));
/// # Ok::<(), raden::InvalidPattern>(())
/// ```
#[derive(Clone, Debug)]
pub struct Router<T> {
    /// A tree of the segments of all patterns. The first node is the root.
    nodes: Vec<Node>,
    routes: Vec<Route<T>>,
}

#[derive(Clone, Debug)]
pub(crate) struct Route<T> {
    pub(crate) method: Option<Method>,
    pub(crate) pattern: String,
    pub(crate) params: Arc<[Param]>,
    pub(crate) handler: T,
}

#[derive(Debug)]
pub(crate) struct Param {
    name: String,
    /// The position of its segment in the path.
    segment: usize,
}

#[derive(Clone, Debug, Default)]
struct Node {
    /// The next nodes by the decoded text of their segment.
    texts: Vec<(String, usize)>,
    /// The next node for a parameter or a `*`.
    any: Option<usize>,
    /// The routes whose pattern ends here.
    ends: Vec<End>,
    /// The routes whose pattern continues with a `*` at the end.
    tails: Vec<End>,
}

#[derive(Clone, Copy, Debug)]
struct End {
    /// `None` means every method.
    method: Option<Method>,
    route: usize,
}

/// The route that matches a path.
pub struct RouteMatch<'a, T> {
    /// The handler of the route.
    pub handler: &'a T,
    params: &'a [Param],
    path: &'a str,
}

impl<T> Router<T> {
    /// Creates a router without routes.
    pub fn new() -> Self {
        Self {
            nodes: vec![Node::default()],
            routes: Vec::new(),
        }
    }

    /// Adds a route for one method, or for every method with `None`.
    ///
    /// The pattern `*` is short for `/*`. An error changes nothing.
    pub fn add(
        &mut self,
        method: impl Into<Option<Method>>,
        pattern: &str,
        handler: T,
    ) -> Result<(), InvalidPattern> {
        let pattern = if pattern == "*" { "/*" } else { pattern };
        let params = parse_params(pattern)?;
        let route = self.routes.len();
        let (path, has_tail) = match pattern.strip_suffix("/*") {
            Some(path) => (path, true),
            None => (pattern, false),
        };

        let mut node = 0;
        let method = method.into();
        for segment in path.split('/').skip(1) {
            if segment.ends_with('?') {
                // The shortest path is `/`, which is one empty segment.
                let end = if node == 0 {
                    self.next_node(node, "")
                } else {
                    node
                };
                self.nodes[end].ends.push(End { method, route });
            }
            node = self.next_node(node, segment);
        }
        let node = &mut self.nodes[node];
        let ends = if has_tail {
            &mut node.tails
        } else {
            &mut node.ends
        };
        ends.push(End { method, route });
        self.routes.push(Route {
            method,
            pattern: pattern.to_owned(),
            params: params.into(),
            handler,
        });
        Ok(())
    }

    /// Returns the first route that matches.
    ///
    /// The path is the one that the client sent. Each segment is decoded after the path is split,
    /// so `%2F` never separates segments.
    pub fn find<'a>(&'a self, method: Method, path: &'a str) -> Option<RouteMatch<'a, T>> {
        let index = self.find_route([method; 2], path)?;
        Some(self.route_match(index, path))
    }

    /// Returns every route that matches, in the order in which they were added.
    pub fn find_all<'a>(&'a self, method: Method, path: &'a str) -> Vec<RouteMatch<'a, T>> {
        let indexes = self.find_routes([method; 2], path);
        let matches = indexes.into_iter();
        matches.map(|index| self.route_match(index, path)).collect()
    }

    fn route_match<'a>(&'a self, index: usize, path: &'a str) -> RouteMatch<'a, T> {
        let route = &self.routes[index];
        RouteMatch {
            handler: &route.handler,
            params: &route.params,
            path,
        }
    }

    /// Returns the index of the first route that matches one of the methods.
    pub(crate) fn find_route(&self, methods: [Method; 2], path: &str) -> Option<usize> {
        let mut best = self.routes.len();
        let mut visit = |route| best = best.min(route);
        self.search(0, methods, path, path.contains('%'), &mut visit);
        (best < self.routes.len()).then_some(best)
    }

    /// Returns the indexes of all routes that match one of the methods, in order.
    pub(crate) fn find_routes(&self, methods: [Method; 2], path: &str) -> Vec<usize> {
        let mut found = Vec::new();
        // An app without middleware skips the search.
        if self.routes.is_empty() {
            return found;
        }
        let mut visit = |route| found.push(route);
        self.search(0, methods, path, path.contains('%'), &mut visit);
        found.sort_unstable();
        found
    }

    /// Returns the routes in the order in which they were added.
    pub(crate) fn into_routes(self) -> Vec<Route<T>> {
        self.routes
    }

    pub(crate) fn len(&self) -> usize {
        self.routes.len()
    }

    pub(crate) fn route(&self, index: usize) -> &Route<T> {
        &self.routes[index]
    }

    /// Visits every route below `node` that matches the rest of the path, in no particular order.
    fn search(
        &self,
        node: usize,
        methods: [Method; 2],
        path: &str,
        encoded: bool,
        visit: &mut impl FnMut(usize),
    ) {
        let node = &self.nodes[node];
        visit_ends(&node.tails, methods, visit);
        let Some(path) = path.strip_prefix('/') else {
            visit_ends(&node.ends, methods, visit);
            return;
        };
        let (segment, rest) = path.split_at(segment_len(path));
        let next = if encoded {
            node.next_text(&decode(segment, false))
        } else {
            node.next_text(segment)
        };
        if let Some(next) = next {
            self.search(next, methods, rest, encoded, visit);
        }
        if let (Some(next), false) = (node.any, segment.is_empty()) {
            self.search(next, methods, rest, encoded, visit);
        }
    }

    /// Returns the node for the next segment of a pattern, and creates it if it is missing.
    fn next_node(&mut self, node: usize, segment: &str) -> usize {
        let new = self.nodes.len();
        let node = &mut self.nodes[node];
        let next = if segment == "*" || segment.starts_with(':') {
            *node.any.get_or_insert(new)
        } else {
            let text = decode(segment, false);
            match node.next_text(&text) {
                Some(next) => next,
                None => {
                    node.texts.push((text.into_owned(), new));
                    new
                }
            }
        };
        if next == new {
            self.nodes.push(Node::default());
        }
        next
    }
}

impl Node {
    /// Segments are short, so comparing the bytes in a plain loop beats `==`.
    fn next_text(&self, segment: &str) -> Option<usize> {
        for (text, next) in &self.texts {
            if text.len() == segment.len() && text.bytes().eq(segment.bytes()) {
                return Some(*next);
            }
        }
        None
    }
}

/// Returns the length of the first segment. Segments are short, so a plain loop beats `str::find`.
fn segment_len(path: &str) -> usize {
    let slash = path.bytes().position(|byte| byte == b'/');
    slash.unwrap_or(path.len())
}

/// Visits the routes of `ends` that accept one of the methods.
fn visit_ends(ends: &[End], methods: [Method; 2], visit: &mut impl FnMut(usize)) {
    for end in ends {
        if end
            .method
            .is_none_or(|accepted| methods.contains(&accepted))
        {
            visit(end.route);
        }
    }
}

impl<T> Default for Router<T> {
    fn default() -> Self {
        Self::new()
    }
}

// A derive would ask for `T: Copy`, which a handler seldom is.
impl<T> Clone for RouteMatch<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for RouteMatch<'_, T> {}

impl<'a, T> RouteMatch<'a, T> {
    /// Returns the decoded value of a parameter.
    ///
    /// It is `None` for an optional parameter that the path does not have. An incomplete percent code
    /// stays as it is, and invalid UTF-8 becomes U+FFFD.
    pub fn param(&self, name: &str) -> Option<Cow<'a, str>> {
        find_param(self.params, self.path, name)
    }
}

/// Returns the decoded value of a parameter in a path that matched its route.
pub(crate) fn find_param<'a>(params: &[Param], path: &'a str, name: &str) -> Option<Cow<'a, str>> {
    let param = params.iter().find(|param| param.name == name)?;
    let mut rest = path;
    for _ in 0..param.segment {
        rest = rest.get(segment_len(rest) + 1..)?;
    }
    // An optional parameter has no segment, or the empty one of the path `/`.
    (!rest.is_empty()).then(|| decode(&rest[..segment_len(rest)], false))
}

/// Checks a pattern and returns its parameters.
pub(crate) fn parse_params(pattern: &str) -> Result<Vec<Param>, InvalidPattern> {
    if !pattern.starts_with('/') {
        return Err(InvalidPattern::Start);
    }
    let mut params: Vec<Param> = Vec::new();
    let mut after_optional = false;
    for (segment, text) in pattern.split('/').enumerate() {
        let optional = text.ends_with('?');
        if after_optional && !optional {
            return Err(InvalidPattern::Optional);
        }
        after_optional = optional;
        if let Some(name) = text.strip_prefix(':') {
            let name = name.strip_suffix('?').unwrap_or(name);
            let is_name = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
            if name.is_empty() || !name.bytes().all(is_name) {
                return Err(InvalidPattern::Param);
            }
            if params.iter().any(|param| param.name == name) {
                return Err(InvalidPattern::DuplicateParam);
            }
            let name = name.to_owned();
            params.push(Param { name, segment });
        } else if text != "*" && text.contains(['*', '?', '#']) {
            return Err(InvalidPattern::Character);
        }
    }
    Ok(params)
}

/// The error for a pattern that a route cannot have.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum InvalidPattern {
    /// The pattern does not start with `/`.
    Start,
    /// The name of a parameter is empty or has a character other than letters, digits and `_`.
    Param,
    /// Two parameters have the same name.
    DuplicateParam,
    /// An optional parameter comes before a segment that is not optional.
    Optional,
    /// A segment has a `*` beside other text, or a `?` or a `#`.
    Character,
    /// The path for a mounted app ends with a `*`.
    Prefix,
}

impl fmt::Display for InvalidPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Start => "a route pattern must start with `/`",
            Self::Param => "a parameter name must have only letters, digits and `_`",
            Self::DuplicateParam => "a route pattern has two parameters with the same name",
            Self::Optional => "only optional parameters can follow an optional parameter",
            Self::Character => "a segment has a `*` beside other text, or a `?` or a `#`",
            Self::Prefix => "the path for a mounted app must not end with a `*`",
        })
    }
}

impl Error for InvalidPattern {}
