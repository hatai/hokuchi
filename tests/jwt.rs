//! Runs `cases/jwt.tsv`, `cases/jwt_sign.tsv` and `cases/jwt_rules.tsv`, which the Blood tests also run.

mod common;

use common::{Random, block_on, columns, random_inputs, show_on_panic, unescape, write_cases};
use hokuchi::{
    App, AppOptions, Base64, Context, HmacSha256, HttpDate, InvalidJwt, InvalidJwtKey, Json,
    JwtKey, JwtRules, Method, Request, Status, bearer_auth_with, json_object, to_json,
};
use std::{error::Error, time::Duration};

/// Each line has the algorithm, the secret, the token, and its claims or the name of the error.
const CASES: &str = include_str!("../cases/jwt.tsv");
/// Each line has the algorithm, the secret, the claims, and the token.
const SIGN_CASES: &str = include_str!("../cases/jwt_sign.tsv");

fn key(algorithm: &str, secret: &[u8]) -> JwtKey {
    let key = match algorithm {
        "HS256" => JwtKey::hs256(secret),
        "HS384" => JwtKey::hs384(secret),
        "HS512" => JwtKey::hs512(secret),
        _ => panic!("no algorithm {algorithm}"),
    };
    let key = key.expect("a long secret");
    assert_eq!(key.algorithm(), algorithm);
    key
}

fn describe(key: &JwtKey, token: &str) -> String {
    match key.verify_signature::<Json>(token) {
        Ok(claims) => to_json(&claims),
        Err(error) => name(&error).to_owned(),
    }
}

fn name(error: &InvalidJwt) -> &'static str {
    match error {
        InvalidJwt::Syntax => "Syntax",
        InvalidJwt::Algorithm => "Algorithm",
        InvalidJwt::Header => "Header",
        InvalidJwt::Signature => "Signature",
        InvalidJwt::Claims(_) => "Claims",
        InvalidJwt::Expired => "Expired",
        InvalidJwt::NotYetValid => "NotYetValid",
        InvalidJwt::Issuer => "Issuer",
        InvalidJwt::Audience => "Audience",
    }
}

fn text(column: &str) -> String {
    String::from_utf8(unescape(column)).expect("UTF-8")
}

#[test]
fn shared_jwt_cases() {
    for line in CASES.lines() {
        let [algorithm, secret, token, result] = columns(line);
        let key = key(algorithm, &unescape(secret));
        assert_eq!(describe(&key, &text(token)), text(result), "{line}");
    }
}

#[test]
fn shared_jwt_sign_cases() {
    for line in SIGN_CASES.lines() {
        let [algorithm, secret, claims, token] = columns(line);
        let key = key(algorithm, &unescape(secret));
        let claims = Json::parse(unescape(claims)).expect("JSON");
        assert_eq!(key.sign(&claims), token, "{line}");
        assert_eq!(key.verify_signature(token), Ok(claims), "{line}");
    }
}

const SECRET: &str = "a key with 32 bytes for one test";

/// Signs any text, also one that is not JSON.
fn sign_text(header: &[u8], claims: &[u8]) -> String {
    let [header, claims] = [header, claims].map(|part| Base64::UrlNoPad.encode(part));
    let mut hmac = HmacSha256::new(SECRET);
    hmac.update(format!("{header}.{claims}"));
    format!(
        "{header}.{claims}.{}",
        Base64::UrlNoPad.encode(hmac.finish())
    )
}

/// Each line has the issuer and the audience of the rules, the tolerance in seconds, the time, the claims, and
/// `ok` or the name of the error. `-` means no issuer or no audience.
const RULE_CASES: &str = include_str!("../cases/jwt_rules.tsv");

fn check_rules(rules: [&str; 4], claims: &[u8]) -> &'static str {
    let [issuer, audience, tolerance, now] = rules;
    let optional = |text: &str| (text != "-").then(|| text.to_owned());
    let mut rules = JwtRules::new(key("HS256", SECRET.as_bytes()));
    assert_eq!(rules.tolerance, Duration::from_secs(60));
    rules.issuer = optional(issuer);
    rules.audience = optional(audience);
    rules.tolerance = Duration::from_secs(tolerance.parse().expect("seconds"));
    let now = HttpDate::from_unix_seconds(now.parse().expect("seconds")).expect("a date");
    let token = sign_text(br#"{"alg":"HS256"}"#, claims);
    match rules.verify::<Json>(&token, now) {
        Ok(_) => "ok",
        Err(error) => name(&error),
    }
}

#[test]
fn shared_jwt_rules_cases() {
    for line in RULE_CASES.lines() {
        let [issuer, audience, tolerance, now, claims, result] = columns(line);
        let rules = [issuer, audience, tolerance, now];
        assert_eq!(check_rules(rules, &unescape(claims)), result, "{line}");
    }
}

#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_jwt_rules_cases() {
    const PARTS: [&[u8]; 9] = [
        b"0",
        b"9",
        b".5",
        b"-",
        b"e2",
        b"\"notes\"",
        b"\"login\"",
        b"null",
        b"[",
    ];
    let inputs: Vec<_> = RULE_CASES
        .lines()
        .map(|line| unescape(columns::<6>(line)[4]))
        .collect();
    let rules = [
        ["-", "-", "60", "1000"],
        ["login", "notes", "60", "1000"],
        ["login", "-", "0", "2000"],
        ["-", "notes", "0", "940"],
    ];
    let cases = random_inputs(&inputs, &PARTS)
        .zip(rules.iter().cycle())
        .map(|(claims, rules)| {
            let result = check_rules(*rules, &claims);
            let [issuer, audience, tolerance, now] = rules.map(|column| column.as_bytes().to_vec());
            [
                issuer,
                audience,
                tolerance,
                now,
                claims,
                result.as_bytes().to_vec(),
            ]
        });
    write_cases("jwt_rules.tsv", cases);
}

#[test]
fn one_of_several_keys_is_enough() {
    let keys = [
        key("HS384", &[b'a'; 48]),
        key("HS256", &[b'b'; 32]),
        key("HS256", &[b'c'; 32]),
    ];
    let mut rules = JwtRules::new(keys[0].clone());
    let now = HttpDate::from_unix_seconds(0).expect("a date");
    let claims = Json::parse(r#"{"exp":1}"#).expect("JSON");
    let check = |rules: &JwtRules, key: &JwtKey| rules.verify::<Json>(&key.sign(&claims), now);
    assert_eq!(check(&rules, &keys[1]), Err(InvalidJwt::Algorithm));
    rules.keys.push(keys[1].clone());
    assert_eq!(check(&rules, &keys[2]), Err(InvalidJwt::Signature));
    rules.keys.push(keys[2].clone());
    for key in &keys {
        assert_eq!(check(&rules, key), Ok(claims.clone()));
    }
    rules.keys.clear();
    assert_eq!(check(&rules, &keys[0]), Err(InvalidJwt::Algorithm));
}

/// Half of the tokens have a wrong text. The others have a right signature for another header and other claims.
#[test]
#[ignore = "writes random cases to the folder FUZZ_CASES"]
fn write_random_jwt_cases() {
    const PARTS: [&[u8]; 8] = [b".", b"=", b"_", b"\"", b"{", b"}", b",", b"\"typ\":"];
    const HEADERS: [&str; 3] = [
        r#"{"alg":"HS256","typ":"JWT"}"#,
        r#"{"typ":"application/jwt","alg":"HS256"}"#,
        r#"{"alg":"none","crit":["exp"]}"#,
    ];
    let key = key("HS256", SECRET.as_bytes());
    let tokens: Vec<_> = CASES
        .lines()
        .map(|line| unescape(columns::<4>(line)[2]))
        .collect();
    let headers = HEADERS.map(|header| header.as_bytes().to_vec());
    let claims: Vec<_> = SIGN_CASES
        .lines()
        .map(|line| unescape(columns::<4>(line)[2]))
        .collect();
    let mut random = Random::from_env();
    let signed = (0..10_000).map(|_| {
        let header = match random.below(2) {
            0 => headers[0].clone(),
            _ => random.change(&headers, &PARTS),
        };
        sign_text(&header, &random.change(&claims, &PARTS)).into_bytes()
    });
    let changed = random_inputs(&tokens, &PARTS).take(10_000);
    let cases = changed.chain(show_on_panic(signed)).map(|token| {
        let result = describe(&key, str::from_utf8(&token).expect("UTF-8"));
        ["HS256".into(), SECRET.into(), token, result.into_bytes()]
    });
    write_cases("jwt.tsv", cases);
}

#[test]
fn a_short_secret_is_an_error() {
    let secret = "x".repeat(63);
    assert_eq!(JwtKey::hs256(&secret[..31]).err(), Some(InvalidJwtKey));
    assert_eq!(JwtKey::hs384(&secret[..47]).err(), Some(InvalidJwtKey));
    assert_eq!(JwtKey::hs512(&secret).err(), Some(InvalidJwtKey));
    assert_eq!(
        InvalidJwtKey.to_string(),
        "the secret of a JWT key is too short"
    );
}

#[test]
fn the_debug_format_hides_the_secret() {
    let key = key("HS256", &[b'x'; 32]);
    assert_eq!(format!("{key:?}"), "JwtKey(\"HS256\")");
}

#[derive(Debug)]
struct Claims {
    sub: u32,
}

json_object!(Claims { sub });

#[test]
fn errors_have_a_text() {
    let key = key("HS256", &[b'x'; 32]);
    let token = key.sign(&Json::Object(vec![("sub".into(), Json::Null)]));
    let error = key
        .verify_signature::<Claims>(&token)
        .expect_err("wrong claims");
    let cause = "invalid JSON: field `sub`: expected an integer at byte 7";
    assert_eq!(
        error.to_string(),
        format!("invalid JWT: wrong claims, {cause}")
    );
    assert_eq!(
        error.source().map(ToString::to_string).as_deref(),
        Some(cause)
    );
    for (error, text) in [
        (InvalidJwt::Syntax, "wrong syntax"),
        (InvalidJwt::Algorithm, "wrong algorithm"),
        (InvalidJwt::Header, "unknown type or extension"),
        (InvalidJwt::Signature, "wrong signature"),
        (InvalidJwt::Expired, "expired"),
        (InvalidJwt::NotYetValid, "not valid yet"),
        (InvalidJwt::Issuer, "wrong issuer"),
        (InvalidJwt::Audience, "wrong audience"),
    ] {
        assert_eq!(error.to_string(), format!("invalid JWT: {text}"));
        assert!(error.source().is_none());
    }
}

#[test]
fn the_rules_protect_a_route() {
    let key = key("HS256", &[b'x'; 32]);
    let rules = JwtRules::new(key.clone());
    let mut app = App::<JwtRules, u32>::with_state(rules, AppOptions::default());
    let check = async |mut c: Context<JwtRules, u32>, token: String| {
        let Ok(claims) = c.state().verify::<Claims>(&token, c.now()?) else {
            return Ok(None);
        };
        c.vars = claims.sub;
        Ok(Some(c))
    };
    app.middleware("*", bearer_auth_with("API", check));
    app.get("/", async |c| c.text(c.vars.to_string()));
    let token = key.sign(&Json::parse(r#"{"exp":1000,"sub":7}"#).expect("JSON"));
    // Without a server, the request has no time.
    for (time, status, body) in [
        (Some(1000), Status::OK, "7"),
        (Some(1060), Status::UNAUTHORIZED, "Unauthorized"),
        (
            None,
            Status::INTERNAL_SERVER_ERROR,
            "500 Internal Server Error",
        ),
    ] {
        let mut request = Request::new(Method::Get, "/").expect("a valid target");
        let value = format!("Bearer {token}");
        request
            .headers
            .set("authorization", value)
            .expect("a valid value");
        request.time = time.and_then(|time| HttpDate::from_unix_seconds(time).ok());
        let response = block_on(app.request(request));
        assert_eq!(response.status, status);
        assert_eq!(str::from_utf8(&response.body), Ok(body));
    }
}
