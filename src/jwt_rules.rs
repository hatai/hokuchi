use crate::{FromJson, HttpDate, InvalidJwt, Json, JwtKey, from_json, json_object};
use std::time::Duration;

/// Which JSON Web Tokens an app accepts.
///
/// [`verify`](Self::verify) checks a token. With [`bearer_auth_with`](crate::bearer_auth_with), it protects
/// routes:
///
/// ```
/// use hokuchi::{App, AppOptions, Context, JwtKey, JwtRules, bearer_auth_with, json_object};
///
/// struct Claims {
///     sub: String,
/// }
///
/// json_object!(Claims { sub });
///
/// #[derive(Default)]
/// struct User {
///     id: String,
/// }
///
/// fn create_app(rules: JwtRules) -> App<JwtRules, User> {
///     let mut app = App::<JwtRules, User>::with_state(rules, AppOptions::default());
///     app.middleware("*", bearer_auth_with("API", async |mut c: Context<JwtRules, User>, token| {
///         let Ok(claims) = c.state().verify::<Claims>(&token, c.now()?) else {
///             return Ok(None);
///         };
///         c.vars.id = claims.sub;
///         Ok(Some(c))
///     }));
///     app.get("/me", async |c| c.text(&c.vars.id));
///     app
/// }
///
/// let mut rules = JwtRules::new(JwtKey::hs256("only an example, use a random one")?);
/// rules.issuer = Some("https://login.example.com".into());
/// rules.audience = Some("notes".into());
/// let app = create_app(rules);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct JwtRules {
    /// The keys, and with them the algorithms. One of them must have signed the token. With two of them, you can
    /// replace a key while the old tokens are still valid.
    pub keys: Vec<JwtKey>,
    /// Who must have made the token, which is the claim `iss`. With `None`, the app accepts each issuer.
    pub issuer: Option<String>,
    /// The name of this app for the issuer. The claim `aud` must be this name, or a list that has it. With
    /// `None`, the app accepts only tokens without that claim.
    pub audience: Option<String>,
    /// How much the clocks of the servers can differ. It is 60 seconds at first.
    pub tolerance: Duration,
}

/// The claims that the rules need. Each one can be of any type, because another server has chosen it.
struct Registered {
    exp: Option<Json>,
    nbf: Option<Json>,
    iss: Option<Json>,
    aud: Option<Json>,
}

json_object!(Registered { exp, nbf, iss, aud });

impl JwtRules {
    /// Creates rules that accept the tokens of one key from every issuer.
    pub fn new(key: JwtKey) -> Self {
        Self {
            keys: vec![key],
            issuer: None,
            audience: None,
            tolerance: Duration::from_secs(60),
        }
    }

    /// Returns the claims of a token if it is valid at this time.
    ///
    /// The token must say when it expires (`exp`). For a token that is valid forever, use
    /// [`JwtKey::verify_signature`].
    pub fn verify<T: FromJson>(&self, token: &str, now: HttpDate) -> Result<T, InvalidJwt> {
        let claims = self.open(token)?;
        self.check(&from_json(&claims).map_err(InvalidJwt::Claims)?, now)?;
        from_json(&claims).map_err(InvalidJwt::Claims)
    }

    fn open(&self, token: &str) -> Result<Vec<u8>, InvalidJwt> {
        let mut error = InvalidJwt::Algorithm;
        for key in &self.keys {
            match key.open(token) {
                Err(InvalidJwt::Algorithm) => {}
                Err(other) => error = other,
                claims => return claims,
            }
        }
        Err(error)
    }

    fn check(&self, claims: &Registered, now: HttpDate) -> Result<(), InvalidJwt> {
        // The times can have a fraction.
        let (now, tolerance) = (now.unix_seconds() as f64, self.tolerance.as_secs_f64());
        let is_over = |end: f64| end + tolerance <= now;
        if claims
            .exp
            .as_ref()
            .and_then(Json::as_f64)
            .is_none_or(is_over)
        {
            return Err(InvalidJwt::Expired);
        }
        let is_early = |start: f64| start - tolerance > now;
        let start = claims.nbf.as_ref().map(Json::as_f64);
        if start.is_some_and(|start| start.is_none_or(is_early)) {
            return Err(InvalidJwt::NotYetValid);
        }
        let issuer = claims.iss.as_ref().and_then(Json::as_str);
        if self.issuer.is_some() && issuer != self.issuer.as_deref() {
            return Err(InvalidJwt::Issuer);
        }
        let is_for_us = match (&self.audience, &claims.aud) {
            (None, audience) => audience.is_none(),
            (Some(name), Some(Json::Array(names))) => {
                names.iter().any(|other| other.as_str() == Some(name))
            }
            (Some(name), audience) => audience.as_ref().and_then(Json::as_str) == Some(name),
        };
        is_for_us.then_some(()).ok_or(InvalidJwt::Audience)
    }
}
