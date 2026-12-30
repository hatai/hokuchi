//! Runs `cases/languages.tsv`, which the Blood tests also run.

mod common;

use common::{Random, block_on, columns, escape, random_inputs, unescape, write_lines};
use hokuchi::{App, AppOptions, LanguageSource, Method, Request, detect_language};

#[derive(Default)]
struct Vars {
    language: &'static str,
}

/// Reads sources such as `path:0,query:lang,header`. `-` means none.
fn sources(text: &'static str) -> Vec<LanguageSource<'static>> {
    let sources = text.split(',').filter(|source| *source != "-");
    let source = |source: &'static str| match source.split_once(':') {
        Some(("path", index)) => LanguageSource::Path(index.parse().expect("an index")),
        Some(("query", name)) => LanguageSource::Query(name),
        Some(("cookie", name)) => LanguageSource::Cookie(name),
        None if source == "header" => LanguageSource::Header,
        _ => panic!("unknown source {source:?}"),
    };
    sources.map(source).collect()
}

/// Returns the language and the values of `Vary` for the first five columns of a case. `None` means that the
/// request is invalid.
fn detect(columns: [&'static str; 5]) -> Option<[String; 2]> {
    let [from, languages, target, cookie, accepted] = columns;
    let languages: Vec<_> = languages.split('|').filter(|name| *name != "-").collect();
    let state = (sources(from), languages);
    let mut app = App::<_, Vars>::with_state(state, AppOptions::default());
    app.middleware("*", async |c, next| {
        let (from, languages) = c.state().clone();
        detect_language(c, next, &from, &languages, |vars, language| {
            vars.language = language;
        })
        .await
    });
    app.get("*", async |c| c.text(c.vars.language));
    let target = String::from_utf8(unescape(target)).ok()?;
    let mut request = Request::new(Method::Get, target).ok()?;
    for (name, value) in [("cookie", cookie), ("accept-language", accepted)] {
        if value != "-" {
            request.headers.append(name, unescape(value)).ok()?;
        }
    }
    let response = block_on(app.request(request));
    let vary: Vec<_> = response.headers.get_all("vary").collect();
    let texts = [response.body, vary.join(&b"|"[..])].map(|text| match &text[..] {
        b"" => "-".to_owned(),
        text => escape(text),
    });
    Some(texts)
}

/// Each line has the sources, the languages with a `|` between them, the target, the headers `Cookie` and
/// `Accept-Language`, the language, and the values of `Vary` with a `|` between them. `-` means none.
#[test]
fn shared_language_cases() {
    for line in include_str!("../cases/languages.tsv").lines() {
        let [from, languages, target, cookie, accepted, language, vary] = columns(line);
        let found = detect([from, languages, target, cookie, accepted]);
        let expected = [language, vary].map(str::to_owned);
        assert_eq!(found, Some(expected), "{line}");
    }
}

/// `scripts/fuzz-editions.mjs` gives these cases to the Blood edition.
#[test]
#[ignore = "scripts/fuzz-editions.mjs runs it"]
fn write_random_language_cases() {
    const PARTS: [&[u8]; 20] = [
        b"/", b"?", b"&", b"=", b"lang", b"lang=", b"ja", b"JA", b"en", b"-", b"us", b"%6a", b"%",
        b"+", b";", b",", b"\"", b"*", b"q=0", b" ",
    ];
    let lines = include_str!("../cases/languages.tsv").lines();
    let lines: Vec<[&'static str; 7]> = lines.map(columns).collect();
    let column =
        |index: usize| -> Vec<_> { lines.iter().map(|line| unescape(line[index])).collect() };
    let [targets, cookies, accepted] = [2, 3, 4].map(column);
    let mut random = Random::from_env();
    let mut text = String::new();
    for target in random_inputs(&targets, &PARTS) {
        let line = lines[random.below(lines.len())];
        let cookie = random.change(&cookies, &PARTS);
        let accepted = random.change(&accepted, &PARTS);
        let request = [&target, &cookie, &accepted].map(|text| escape(text));
        // The case lives as long as the program, like the ones of the file.
        let request: &'static [String; 3] = Box::leak(Box::new(request));
        let [target, cookie, accepted] = request.each_ref().map(String::as_str);
        let case = [line[0], line[1], target, cookie, accepted];
        if let Some(found) = detect(case) {
            text += &format!("{}\t{}\n", case.join("\t"), found.join("\t"));
        }
    }
    write_lines("languages.tsv", &text);
}
