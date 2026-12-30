use crate::{
    Headers, Method,
    expression::Expression,
    host::{HostPattern, label_at},
    percent::decode,
};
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
/// A parameter can have an expression in braces, such as `/posts/:id{[0-9]+}`. The route then matches
/// only if the expression matches the whole decoded segment. The syntax is a part of the regular
/// expressions of JavaScript, and the time for a match is linear in the length of the segment.
///
/// ```
/// use hokuchi::{Method, Router};
///
/// let mut router = Router::new();
/// router.add(Method::Get, "/users/:id", "user")?;
/// router.add(None, "/*", "fallback")?;
///
/// let found = router.find(Method::Get, "/users/42").expect("a route");
/// assert_eq!(*found.handler, "user");
/// assert_eq!(found.param("id").as_deref(), Some("42"));
/// # Ok::<(), hokuchi::InvalidPattern>(())
/// ```
#[derive(Clone, Debug)]
pub struct Router<T> {
    /// A tree of the segments of all patterns. The first node is the root.
    nodes: Vec<Node>,
    routes: Vec<Route<T>>,
    /// Every method of a route, once.
    methods: Vec<Method>,
    /// Whether a `/` at the end of a path counts.
    pub(crate) strict: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Route<T> {
    pub(crate) method: Option<Method>,
    pub(crate) pattern: String,
    /// Only requests for this host match, if there is one.
    pub(crate) host: Option<HostPattern>,
    pub(crate) params: Arc<[Param]>,
    /// The expressions of its parameters, and the positions of their segments in the path.
    expressions: Vec<(Expression, usize)>,
    pub(crate) handler: T,
}

#[derive(Debug)]
pub(crate) struct Param {
    name: String,
    /// The position of its segment in the path, or of its label in the host name.
    index: usize,
    is_in_host: bool,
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
            methods: Vec::new(),
            strict: true,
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
        self.add_for_host(method, pattern, None, handler)
    }

    /// Adds a route that only requests for a host match.
    pub(crate) fn add_for_host(
        &mut self,
        method: impl Into<Option<Method>>,
        pattern: &str,
        host: Option<HostPattern>,
        handler: T,
    ) -> Result<(), InvalidPattern> {
        let pattern = if pattern == "*" { "/*" } else { pattern };
        let mut segments = parse_pattern(pattern)?;
        let has_tail = matches!(segments.last(), Some(Segment::Any));
        // Without `strict`, the search never sees a `/` at the end of the path.
        let has_slash = matches!(segments.last(), Some(Segment::Text("")));
        if has_tail || !self.strict && has_slash && segments.len() > 1 {
            segments.pop();
        }

        let route = self.routes.len();
        let method = method.into();
        let mut params = Vec::new();
        let mut expressions = Vec::new();
        let mut node = 0;
        for (index, segment) in segments.into_iter().enumerate() {
            node = match segment {
                Segment::Text(text) => self.text_node(node, text),
                Segment::Any => self.any_node(node),
                Segment::Param {
                    name,
                    expression,
                    is_optional,
                } => {
                    if is_optional {
                        // The shortest path is `/`, which is one empty segment.
                        let end = if node == 0 {
                            self.text_node(node, "")
                        } else {
                            node
                        };
                        self.nodes[end].ends.push(End { method, route });
                    }
                    params.push(Param {
                        name: name.to_owned(),
                        index: index + 1,
                        is_in_host: false,
                    });
                    expressions.extend(expression.map(|expression| (expression, index + 1)));
                    self.any_node(node)
                }
            };
        }
        let node = &mut self.nodes[node];
        let ends = if has_tail {
            &mut node.tails
        } else {
            &mut node.ends
        };
        ends.push(End { method, route });
        self.methods
            .extend(method.filter(|method| !self.methods.contains(method)));
        for (name, index) in host.iter().flat_map(HostPattern::params) {
            params.push(Param {
                name: name.to_owned(),
                index,
                is_in_host: true,
            });
        }
        self.routes.push(Route {
            method,
            pattern: pattern.to_owned(),
            host,
            params: params.into(),
            expressions,
            handler,
        });
        Ok(())
    }

    /// Returns the first route that matches.
    ///
    /// The path is the one that the client sent. Each segment is decoded after the path is split,
    /// so `%2F` never separates segments.
    pub fn find<'a>(&'a self, method: Method, path: &'a str) -> Option<RouteMatch<'a, T>> {
        let index = self.find_route([method; 2], path, None)?;
        Some(self.route_match(index, path))
    }

    /// Returns every route that matches, in the order in which they were added.
    pub fn find_all<'a>(&'a self, method: Method, path: &'a str) -> Vec<RouteMatch<'a, T>> {
        let indexes = self.find_routes([method; 2], path, None);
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
    pub(crate) fn find_route(
        &self,
        methods: [Method; 2],
        path: &str,
        headers: Option<&Headers>,
    ) -> Option<usize> {
        let mut best = self.routes.len();
        let mut visit = |route| best = best.min(route);
        self.visit_matches(methods, path, &mut visit);
        if best == self.routes.len() {
            return None;
        }
        if self.accepts(best, path, headers) {
            return Some(best);
        }
        self.find_accepted(methods, path, headers)
    }

    /// Finds the first route again, because the expressions or the host of the best one do not match.
    #[cold]
    fn find_accepted(
        &self,
        methods: [Method; 2],
        path: &str,
        headers: Option<&Headers>,
    ) -> Option<usize> {
        self.find_routes(methods, path, headers).first().copied()
    }

    /// Returns the methods of the routes that match a path, in the order in which the router got each one.
    pub(crate) fn find_methods(&self, path: &str, headers: &Headers) -> Vec<Method> {
        let has_route =
            |method: &Method| self.find_route([*method; 2], path, Some(headers)).is_some();
        self.methods.iter().copied().filter(has_route).collect()
    }

    /// Returns the indexes of all routes that match one of the methods, in order.
    pub(crate) fn find_routes(
        &self,
        methods: [Method; 2],
        path: &str,
        headers: Option<&Headers>,
    ) -> Vec<usize> {
        let mut found = Vec::new();
        // An app without middleware skips the search.
        if self.routes.is_empty() {
            return found;
        }
        let mut visit = |route| found.push(route);
        self.visit_matches(methods, path, &mut visit);
        found.retain(|route| self.accepts(*route, path, headers));
        found.sort_unstable();
        found
    }

    /// Returns the routes in the order in which they were added.
    pub(crate) fn into_routes(self) -> Vec<Route<T>> {
        self.routes
    }

    /// Returns the routes in the order in which they were added.
    pub(crate) fn routes(&self) -> &[Route<T>] {
        &self.routes
    }

    pub(crate) fn len(&self) -> usize {
        self.routes.len()
    }

    pub(crate) fn route(&self, index: usize) -> &Route<T> {
        &self.routes[index]
    }

    /// Checks the host and the expressions of a route whose segments match the path.
    fn accepts(&self, route: usize, path: &str, headers: Option<&Headers>) -> bool {
        let route = &self.routes[route];
        if let Some(pattern) = &route.host
            && !headers.is_some_and(|headers| pattern.matches(headers))
        {
            return false;
        }
        let is_match = |(expression, index): &(Expression, usize)| {
            segment_at(path, *index).is_none_or(|text| expression.matches(&decode(text, false)))
        };
        route.expressions.iter().all(is_match)
    }

    /// Visits every route that matches one of the methods, in no particular order. It ignores the
    /// expressions of parameters.
    fn visit_matches(&self, methods: [Method; 2], path: &str, visit: &mut impl FnMut(usize)) {
        let path = if self.strict || path == "/" {
            path
        } else {
            path.strip_suffix('/').unwrap_or(path)
        };
        self.search(0, methods, path, path.contains('%'), visit);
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

    /// Returns the next node for a text in a pattern, and creates it if it is missing.
    fn text_node(&mut self, node: usize, text: &str) -> usize {
        let text = decode(text, false);
        self.nodes[node].next_text(&text).unwrap_or_else(|| {
            let new = self.nodes.len();
            self.nodes[node].texts.push((text.into_owned(), new));
            self.nodes.push(Node::default());
            new
        })
    }

    /// Returns the next node for any text, and creates it if it is missing.
    fn any_node(&mut self, node: usize) -> usize {
        let new = self.nodes.len();
        let next = *self.nodes[node].any.get_or_insert(new);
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
        find_param(self.params, self.path, || None, name)
    }
}

/// Returns the decoded value of a parameter in a path or a host name that matched its route.
pub(crate) fn find_param<'a>(
    params: &[Param],
    path: &'a str,
    host: impl FnOnce() -> Option<&'a str>,
    name: &str,
) -> Option<Cow<'a, str>> {
    let param = params.iter().find(|param| param.name == name)?;
    if param.is_in_host {
        return label_at(host()?, param.index);
    }
    segment_at(path, param.index).map(|text| decode(text, false))
}

/// Returns the segment with the index of a path or a host name. An empty segment counts as missing.
pub(crate) fn segment_at(path: &str, index: usize) -> Option<&str> {
    let mut rest = path;
    for _ in 0..index {
        rest = rest.get(segment_len(rest) + 1..)?;
    }
    // A path that ends with a `/` has an empty segment there.
    Some(&rest[..segment_len(rest)]).filter(|segment| !segment.is_empty())
}

pub(crate) fn is_param_name(name: &str) -> bool {
    let is_allowed = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    !name.is_empty() && name.bytes().all(is_allowed)
}

/// A segment of a pattern.
pub(crate) enum Segment<'a> {
    Text(&'a str),
    Any,
    Param {
        name: &'a str,
        expression: Option<Expression>,
        is_optional: bool,
    },
}

/// Splits a pattern into its segments.
pub(crate) fn parse_pattern(pattern: &str) -> Result<Vec<Segment<'_>>, InvalidPattern> {
    let Some(path) = pattern.strip_prefix('/') else {
        return Err(InvalidPattern::Start);
    };
    let mut segments = Vec::new();
    for text in path.split('/') {
        let segment = parse_segment(text)?;
        if segments.last().is_some_and(Segment::is_optional) && !segment.is_optional() {
            return Err(InvalidPattern::Optional);
        }
        let mut names = segments.iter().filter_map(Segment::name);
        if segment
            .name()
            .is_some_and(|name| names.any(|other| other == name))
        {
            return Err(InvalidPattern::DuplicateParam);
        }
        segments.push(segment);
    }
    Ok(segments)
}

fn parse_segment(text: &str) -> Result<Segment<'_>, InvalidPattern> {
    let Some(param) = text.strip_prefix(':') else {
        return match text {
            "*" => Ok(Segment::Any),
            _ if text.contains(['*', '?', '#']) => Err(InvalidPattern::Character),
            _ => Ok(Segment::Text(text)),
        };
    };
    let is_optional = param.ends_with('?');
    let param = param.strip_suffix('?').unwrap_or(param);
    let (name, expression) = match param.split_once('{') {
        Some((name, expression)) => (name, Some(expression)),
        None => (param, None),
    };
    if !is_param_name(name) {
        return Err(InvalidPattern::Param);
    }
    let expression = expression.map(|text| {
        let source = text.strip_suffix('}').ok_or(InvalidPattern::Expression)?;
        Expression::new(source).map_err(|_| InvalidPattern::Expression)
    });
    Ok(Segment::Param {
        name,
        expression: expression.transpose()?,
        is_optional,
    })
}

impl Segment<'_> {
    fn name(&self) -> Option<&str> {
        match self {
            Self::Param { name, .. } => Some(name),
            Self::Text(_) | Self::Any => None,
        }
    }

    fn is_optional(&self) -> bool {
        matches!(
            self,
            Self::Param {
                is_optional: true,
                ..
            }
        )
    }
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
    /// hokuchi does not support the expression of a parameter, or it is too large.
    Expression,
    /// A segment has a `*` beside other text, or a `?` or a `#`.
    Character,
    /// The path for a mounted app ends with a `*`.
    Prefix,
    /// A host name has a port, or a label that is not text, `:name` or `*`.
    Host,
    /// An app for a host name contains another app for a host name.
    NestedHost,
}

impl fmt::Display for InvalidPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Start => "a route pattern must start with `/`",
            Self::Param => "a parameter name must have only letters, digits and `_`",
            Self::DuplicateParam => "a route pattern has two parameters with the same name",
            Self::Optional => "only optional parameters can follow an optional parameter",
            Self::Expression => {
                "the expression of a parameter is too large, or has syntax that hokuchi does not support"
            }
            Self::Character => "a segment has a `*` beside other text, or a `?` or a `#`",
            Self::Prefix => "the path for a mounted app must not end with a `*`",
            Self::Host => {
                "a host name must have only labels with letters, digits, `-` and `_`, or `:name`, or `*`"
            }
            Self::NestedHost => "an app for a host name must not contain another one",
        })
    }
}

impl Error for InvalidPattern {}
