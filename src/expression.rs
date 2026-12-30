//! The expressions of path parameters, such as `[0-9]+` in `/posts/:id{[0-9]+}`.
//!
//! The syntax is a part of the regular expressions of JavaScript. The page "Routing" of the
//! documentation lists it.

/// The error for an expression that hokuchi does not support, or that is too large.
#[derive(Debug)]
pub(crate) struct InvalidExpression;

/// An expression as a table. A text takes one step in it for each character, so the time for a match
/// is linear in the length of the text.
#[derive(Clone, Debug)]
pub(crate) struct Expression {
    /// The first character of each class, in order. All characters of a class have the same effect.
    classes: Vec<u32>,
    /// The next state for each state and each class. The first state is the start.
    next: Vec<usize>,
    /// Whether a text can end in each state.
    ends: Vec<bool>,
}

/// These limits keep the time and the memory for an expression such as `((a{99}){99}){99}` small.
const MAX_PLACES: usize = 500;
const MAX_LINKS: usize = 5_000;
const MAX_TABLE: usize = 10_000;
/// Each group in another one takes space on the stack.
const MAX_DEPTH: usize = 50;

/// Ranges of characters, which include both ends.
type Ranges = Vec<(u32, u32)>;

const DIGITS: &[(u32, u32)] = &[(0x30, 0x39)];
const WORDS: &[(u32, u32)] = &[(0x30, 0x39), (0x41, 0x5a), (0x5f, 0x5f), (0x61, 0x7a)];
const SPACES: &[(u32, u32)] = &[(0x09, 0x0d), (0x20, 0x20)];

/// A place in an expression that takes one character. `a{3}` has three places.
struct Place {
    accepts: Ranges,
    /// The places that can take the next character.
    next: Vec<usize>,
}

/// A part of an expression, by its places.
struct Part {
    first: Vec<usize>,
    last: Vec<usize>,
    can_be_empty: bool,
}

struct Parser {
    source: Vec<char>,
    at: usize,
    places: Vec<Place>,
    /// The number of all `next` in the places.
    links: usize,
    /// The number of groups around the current character.
    depth: usize,
}

impl Expression {
    pub(crate) fn new(source: &str) -> Result<Self, InvalidExpression> {
        let mut parser = Parser {
            source: source.chars().collect(),
            at: 0,
            places: Vec::new(),
            links: 0,
            depth: 0,
        };
        let part = parser.alternatives()?;
        if parser.at < parser.source.len() {
            return Err(InvalidExpression);
        }
        // This place takes no character. A text can end when it is next.
        let end = parser.place(Ranges::new())?;
        let part = parser.join(part, end)?;
        Self::from_places(&parser.places, part.first)
    }

    /// Creates a state for each set of places that can be next at the same time.
    fn from_places(places: &[Place], start: Vec<usize>) -> Result<Self, InvalidExpression> {
        let ranges = places.iter().flat_map(|place| &place.accepts);
        let mut classes: Vec<u32> = ranges.flat_map(|(from, to)| [*from, to + 1]).collect();
        classes.push(0);
        classes.sort_unstable();
        classes.dedup();

        let mut states = vec![start];
        let mut next = Vec::new();
        let mut state = 0;
        while state < states.len() {
            for character in &classes {
                let from = states[state].iter().map(|place| &places[*place]);
                let from = from.filter(|place| contains(&place.accepts, *character));
                let mut set: Vec<usize> = from.flat_map(|place| &place.next).copied().collect();
                set.sort_unstable();
                set.dedup();
                let known = states.iter().position(|state| *state == set);
                next.push(known.unwrap_or(states.len()));
                if known.is_none() {
                    states.push(set);
                }
            }
            if next.len() > MAX_TABLE {
                return Err(InvalidExpression);
            }
            state += 1;
        }
        let end = places.len() - 1;
        let ends = states.iter().map(|state| state.contains(&end)).collect();
        Ok(Self {
            classes,
            next,
            ends,
        })
    }

    /// Returns whether the expression matches the whole text.
    pub(crate) fn matches(&self, text: &str) -> bool {
        let mut state = 0;
        for character in text.chars() {
            let character = u32::from(character);
            let class = self.classes.partition_point(|first| *first <= character) - 1;
            state = self.next[state * self.classes.len() + class];
        }
        self.ends[state]
    }
}

impl Parser {
    /// Parses `a|b`, up to a `)` or the end.
    fn alternatives(&mut self) -> Result<Part, InvalidExpression> {
        let mut part = self.sequence()?;
        while self.skip('|') {
            let other = self.sequence()?;
            part.first.extend(other.first);
            part.last.extend(other.last);
            part.can_be_empty |= other.can_be_empty;
        }
        Ok(part)
    }

    /// Parses at least one item.
    fn sequence(&mut self) -> Result<Part, InvalidExpression> {
        let mut part = self.item()?;
        while !matches!(self.peek(), None | Some('|' | ')')) {
            let next = self.item()?;
            part = self.join(part, next)?;
        }
        Ok(part)
    }

    /// Parses one item and its repetition.
    fn item(&mut self) -> Result<Part, InvalidExpression> {
        let start = self.at;
        let mut copy = self.single()?;
        let (min, max) = self.repetition()?;
        let end = self.at;

        // `a{2,4}` is `aa(a(a)?)?`, from the inside to the outside. Each copy needs its own places.
        let count = min.max(max.unwrap_or(1));
        if max.is_none() {
            self.connect(&copy.last, &copy.first)?;
        }
        copy.can_be_empty |= min < count;
        for done in 1..count {
            self.at = start;
            let next = self.single()?;
            copy = self.join(next, copy)?;
            copy.can_be_empty |= min < count - done;
        }
        self.at = end;
        Ok(copy)
    }

    /// Returns the least and the greatest number of copies. `None` means no limit.
    fn repetition(&mut self) -> Result<(usize, Option<usize>), InvalidExpression> {
        if self.skip('*') {
            return Ok((0, None));
        }
        if self.skip('+') {
            return Ok((1, None));
        }
        if self.skip('?') {
            return Ok((0, Some(1)));
        }
        if !self.skip('{') {
            return Ok((1, Some(1)));
        }
        let min = self.number()?;
        let max = if !self.skip(',') {
            Some(min)
        } else if self.peek() == Some('}') {
            None
        } else {
            Some(self.number()?)
        };
        if !self.skip('}') || max.is_some_and(|max| max == 0 || max < min) {
            return Err(InvalidExpression);
        }
        Ok((min, max))
    }

    fn number(&mut self) -> Result<usize, InvalidExpression> {
        let mut digits = String::new();
        while let Some(digit) = self.peek().filter(char::is_ascii_digit) {
            digits.push(digit);
            self.at += 1;
        }
        digits.parse().map_err(|_| InvalidExpression)
    }

    /// Parses a character, a class in brackets, or a group.
    fn single(&mut self) -> Result<Part, InvalidExpression> {
        let ranges = match self.take()? {
            '(' => {
                if self.skip('?') && !self.skip(':') {
                    return Err(InvalidExpression);
                }
                if self.depth == MAX_DEPTH {
                    return Err(InvalidExpression);
                }
                self.depth += 1;
                let part = self.alternatives()?;
                self.depth -= 1;
                return if self.skip(')') {
                    Ok(part)
                } else {
                    Err(InvalidExpression)
                };
            }
            '[' => self.brackets()?,
            '.' => others(Ranges::new()),
            '\\' => self.escape()?,
            ')' | ']' | '{' | '}' | '*' | '+' | '?' | '|' | '^' | '$' => {
                return Err(InvalidExpression);
            }
            character => one(character),
        };
        self.place(ranges)
    }

    /// Parses the rest of `[a-z]`.
    fn brackets(&mut self) -> Result<Ranges, InvalidExpression> {
        let is_negated = self.skip('^');
        let mut ranges = Ranges::new();
        while ranges.is_empty() || !self.skip(']') {
            let mut set = self.bracket_item()?;
            // A `-` before the `]` is a plain character.
            if self.peek() == Some('-') && self.source.get(self.at + 1) != Some(&']') {
                self.at += 1;
                let end = self.bracket_item()?;
                let (from, to) = (one_character(&set)?, one_character(&end)?);
                if from > to {
                    return Err(InvalidExpression);
                }
                set = vec![(from, to)];
            }
            ranges.extend(set);
        }
        Ok(if is_negated { others(ranges) } else { ranges })
    }

    fn bracket_item(&mut self) -> Result<Ranges, InvalidExpression> {
        match self.take()? {
            ']' => Err(InvalidExpression),
            '\\' => self.escape(),
            character => Ok(one(character)),
        }
    }

    /// Parses the character after a `\`.
    fn escape(&mut self) -> Result<Ranges, InvalidExpression> {
        Ok(match self.take()? {
            'd' => DIGITS.to_vec(),
            'D' => others(DIGITS.to_vec()),
            'w' => WORDS.to_vec(),
            'W' => others(WORDS.to_vec()),
            's' => SPACES.to_vec(),
            'S' => others(SPACES.to_vec()),
            character if character.is_ascii_punctuation() => one(character),
            _ => return Err(InvalidExpression),
        })
    }

    fn peek(&self) -> Option<char> {
        self.source.get(self.at).copied()
    }

    fn take(&mut self) -> Result<char, InvalidExpression> {
        let character = self.peek().ok_or(InvalidExpression)?;
        self.at += 1;
        Ok(character)
    }

    /// Skips a character if it is the next one.
    fn skip(&mut self, character: char) -> bool {
        let is_next = self.peek() == Some(character);
        self.at += usize::from(is_next);
        is_next
    }

    fn place(&mut self, accepts: Ranges) -> Result<Part, InvalidExpression> {
        let place = self.places.len();
        if place == MAX_PLACES {
            return Err(InvalidExpression);
        }
        self.places.push(Place {
            accepts,
            next: Vec::new(),
        });
        Ok(Part {
            first: vec![place],
            last: vec![place],
            can_be_empty: false,
        })
    }

    /// Puts one part after another.
    fn join(&mut self, mut part: Part, next: Part) -> Result<Part, InvalidExpression> {
        self.connect(&part.last, &next.first)?;
        if part.can_be_empty {
            part.first.extend(next.first);
        }
        if next.can_be_empty {
            part.last.extend(next.last);
        } else {
            part.last = next.last;
        }
        part.can_be_empty &= next.can_be_empty;
        Ok(part)
    }

    fn connect(&mut self, last: &[usize], first: &[usize]) -> Result<(), InvalidExpression> {
        self.links += last.len() * first.len();
        if self.links > MAX_LINKS {
            return Err(InvalidExpression);
        }
        for place in last {
            self.places[*place].next.extend(first);
        }
        Ok(())
    }
}

fn one(character: char) -> Ranges {
    vec![(character.into(), character.into())]
}

/// A set such as `\d` cannot be the end of a range. Its first range has several characters.
fn one_character(ranges: &[(u32, u32)]) -> Result<u32, InvalidExpression> {
    let (from, to) = ranges[0];
    if from == to {
        Ok(from)
    } else {
        Err(InvalidExpression)
    }
}

fn contains(ranges: &[(u32, u32)], character: u32) -> bool {
    let mut ranges = ranges.iter();
    ranges.any(|(from, to)| (*from..=*to).contains(&character))
}

/// Returns all characters outside the ranges.
fn others(mut ranges: Ranges) -> Ranges {
    ranges.sort_unstable();
    let mut others = Ranges::new();
    let mut from = 0;
    for (start, end) in ranges {
        if from < start {
            others.push((from, start - 1));
        }
        from = from.max(end + 1);
    }
    others.push((from, char::MAX.into()));
    others
}
