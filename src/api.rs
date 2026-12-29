use crate::List;
use dekopon_provider_sdk::provider::{
    Code, Failure, Header, Http, HttpBuildError, HttpError, HttpErrorCode, Request, Response,
    method,
};
use http::{Uri, uri::Authority};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde_json::Value;

// Reserve the broker's header allowance within its default 4 MiB response limit.
const MAX_BODY_BYTES: usize = (4096 - 64) * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Correct these Sentry settings: {0}.")]
    Settings(String),
    #[error("Use --since with whole hours or days from 1h to 14d.")]
    Window,
    #[error("Use --limit with a number from 1 to 25.")]
    Limit,
    #[error(
        "Use an issue link from the configured Sentry host and organization, a short ID or a number."
    )]
    Reference(#[source] Option<http::uri::InvalidUri>),
    #[error("This issue is outside the configured project. Choose one from sentry issues.")]
    Project,
    #[error("Check the configured Sentry API host.")]
    Request(#[from] HttpBuildError),
    #[error("Sentry rejected the login (401). Check the broker credential.")]
    Login,
    #[error("Sentry denied access (403). Check project access and event:read.")]
    Forbidden,
    #[error("Sentry could not find this resource (404). Check the link or use the issue number.")]
    Missing,
    #[error(
        "Sentry could not find the configured organization, project or environment (404). Ask the operator to check the settings."
    )]
    MissingScope,
    #[error("Sentry rate limit reached (429). Wait {0} before trying again.")]
    RateLimited(String),
    #[error("Sentry returned a server error ({0}). Try again later.")]
    Server(u16),
    #[error("Sentry returned HTTP {0}. Check the request and API host.")]
    Status(u16),
    #[error("The Sentry request timed out. Try again later.")]
    Timeout,
    #[error(
        "The Sentry response was too large. Use a smaller --limit for lists or check Sentry directly."
    )]
    Large,
    #[error("Sentry returned invalid JSON. Check the API host.")]
    Json(#[source] serde_json::Error),
    #[error("Sentry returned unexpected issue or event data. Check the API host.")]
    Data(#[source] serde_json::Error),
    #[error("The Sentry connection failed ({0}). Check broker access to the API host.")]
    Transport(HttpErrorCode),
    #[error("Could not write Sentry results. Check the output stream.")]
    Output(#[from] std::io::Error),
}

impl Failure for Error {
    fn code(&self) -> Code {
        match self {
            Self::Window | Self::Limit | Self::Reference(_) => Code::INVALID_INPUT,
            Self::Settings(_) => Code::INVALID_SETTINGS,
            Self::Project => Code::new("wrong-project"),
            Self::Request(_) => Code::new("invalid-request"),
            Self::Login => Code::new("unauthorized"),
            Self::Forbidden => Code::new("forbidden"),
            Self::Missing | Self::MissingScope => Code::new("not-found"),
            Self::RateLimited(_) => Code::new("rate-limited").exiting(75),
            Self::Server(_) => Code::new("server-error"),
            Self::Status(_) => Code::new("http-error"),
            Self::Timeout => Code::new("timeout").exiting(124),
            Self::Large => Code::new("response-too-large"),
            Self::Json(_) => Code::new("invalid-json"),
            Self::Data(_) => Code::new("invalid-data"),
            Self::Transport(_) => Code::new("connection-failed"),
            Self::Output(_) => Code::new("output-failed"),
        }
    }
}

impl From<HttpError> for Error {
    fn from(error: HttpError) -> Self {
        match error.code {
            HttpErrorCode::Timeout => Self::Timeout,
            HttpErrorCode::ResponseTooLarge => Self::Large,
            code => Self::Transport(code),
        }
    }
}

pub(crate) struct Config<'a> {
    host: &'a str,
    org: &'a str,
    pub project: u64,
    pub environment: &'a str,
}

pub(crate) fn slug(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

impl<'a> Config<'a> {
    pub fn parse(settings: &'a Value) -> Result<Self, Error> {
        let mut problems = Vec::new();
        if let Some(fields) = settings.as_object() {
            for key in fields.keys() {
                if !matches!(
                    key.as_str(),
                    "apiHost" | "organization" | "projectId" | "environment"
                ) {
                    problems.push(format!("unknown key {:?}", key));
                }
            }
        }
        let host = settings["apiHost"].as_str().unwrap_or("");
        let org = settings["organization"].as_str().unwrap_or("");
        let project = settings["projectId"].as_u64().unwrap_or(0);
        let environment = settings["environment"].as_str().unwrap_or("");
        if !host.parse::<Authority>().is_ok_and(|a| {
            !a.host().is_empty()
                && !host.contains('@')
                && a.host().split('.').all(slug)
                && (!host.contains(':') || a.port_u16().is_some_and(|port| port != 0))
        }) {
            problems.push("apiHost must be a hostname with optional port".into());
        }
        if !slug(org) {
            problems.push("organization must be a slug".into());
        }
        if project == 0 {
            problems.push("projectId must be a positive integer".into());
        }
        if environment.is_empty()
            || environment.len() > 64
            || environment.contains(['/', ' '])
            || environment.chars().any(char::is_control)
            || environment == "None"
        {
            problems.push("environment must be a Sentry environment name".into());
        }
        if !problems.is_empty() {
            return Err(Error::Settings(problems.join(", ")));
        }
        Ok(Self {
            host,
            org,
            project,
            environment,
        })
    }

    pub fn link(&self, issue: &Issue) -> String {
        format!(
            "https://{}/organizations/{}/issues/{}/",
            self.host, self.org, issue.id
        )
    }

    fn get(&self, http: &Http, suffix: &str) -> Result<Response, Error> {
        let uri = format!(
            "https://{}/api/0/organizations/{}/issues/{suffix}",
            self.host, self.org
        );
        let response = http.send(Request::new(method::GET, uri)?)?;
        match response.status {
            200 if response.body.len() > MAX_BODY_BYTES => Err(Error::Large),
            200 => Ok(response),
            401 => Err(Error::Login),
            403 => Err(Error::Forbidden),
            404 => Err(Error::Missing),
            408 => Err(Error::Timeout),
            429 => Err(Error::RateLimited(rate_limit_wait(&response.headers))),
            status @ 500..=599 => Err(Error::Server(status)),
            status => Err(Error::Status(status)),
        }
    }

    fn environment_param(&self) -> String {
        const SAFE: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
            .remove(b'-')
            .remove(b'.')
            .remove(b'_')
            .remove(b'~');
        format!(
            "environment={}",
            utf8_percent_encode(self.environment, SAFE)
        )
    }

    pub fn list(&self, http: &Http, options: &List) -> Result<(Vec<Issue>, Coverage), Error> {
        let mut query = format!(
            "?project={}&{}&statsPeriod={}&sort=user&limit={}&query=is%3Aunresolved%20issue.category%3Aerror",
            self.project,
            self.environment_param(),
            options.since,
            options.limit
        );
        if options.new {
            query.push_str("%20firstSeen%3A-");
            query.push_str(&options.since);
        }
        let response = match self.get(http, &query) {
            Err(Error::Missing) => return Err(Error::MissingScope),
            result => result?,
        };
        let more = headers(&response.headers, "link").any(|line| {
            line.split(',').any(|link| {
                let param = |name| {
                    link.split(';').skip(1).find_map(|s| {
                        let (key, value) = s.trim().split_once('=')?;
                        (key == name).then(|| value.trim_matches('"'))
                    })
                };
                param("rel") == Some("next") && param("results") != Some("false")
            })
        });
        let issues: Vec<Issue> = decode(&response)?;
        let count = |name| {
            headers(&response.headers, name)
                .next()
                .map(|s| s.trim().parse::<usize>())
        };
        let minimum = issues.len() + usize::from(more);
        let coverage = match count("x-hits") {
            Some(Ok(n)) if n >= minimum => match count("x-max-hits") {
                None => Coverage::Exact(n),
                Some(Ok(cap)) if n < cap => Coverage::Exact(n),
                Some(_) => Coverage::AtLeast(n),
            },
            _ if more => Coverage::More,
            _ => Coverage::Unknown,
        };
        Ok((issues, coverage))
    }

    pub fn issue(&self, http: &Http, target: &IssueRef) -> Result<Issue, Error> {
        let issue: Issue = decode(&self.get(
            http,
            &format!("{}/?{}", target.id, self.environment_param()),
        )?)?;
        if issue.project.id != self.project {
            return Err(Error::Project);
        }
        Ok(issue)
    }

    pub fn event(&self, http: &Http, target: &IssueRef, issue: &Issue) -> Result<Event, Error> {
        let event = match &target.event {
            Some(id) => format!("{id}/"),
            None => format!("latest/?{}", self.environment_param()),
        };
        let response = match self.get(http, &format!("{}/events/{event}", issue.id)) {
            Err(Error::Missing) if target.event.is_none() => return Ok(Event::Absent),
            result => result?,
        };
        let event: EventData = decode(&response)?;
        let mut environments = event
            .environment
            .as_deref()
            .into_iter()
            .chain(event.tags("environment"))
            .peekable();
        if target.event.is_some() && environments.peek().is_none() {
            return Ok(Event::Hidden(EnvironmentError::Missing));
        }
        for environment in environments {
            if environment != self.environment {
                return Ok(Event::Hidden(EnvironmentError::Mismatch));
            }
        }
        Ok(Event::Found(event))
    }
}

pub(crate) enum Coverage {
    Exact(usize),
    AtLeast(usize),
    More,
    Unknown,
}

fn headers<'a>(
    headers: &'a [Header],
    name: &'a str,
) -> impl Iterator<Item = std::borrow::Cow<'a, str>> {
    headers
        .iter()
        .filter(move |h| h.name.eq_ignore_ascii_case(name))
        .map(|h| String::from_utf8_lossy(&h.value))
}

fn rate_limit_wait(fields: &[Header]) -> String {
    let seconds = |name| {
        headers(fields, name)
            .map(|line| line.trim().to_owned())
            .find(|s| s.len() <= 10 && number(s))
    };
    if let Some(delay) = seconds("retry-after") {
        return format!("{delay} seconds");
    }
    if let Some(reset) = seconds("x-sentry-rate-limit-reset")
        && let Ok(timestamp) = reset.parse()
        && let Ok(utc) = time::OffsetDateTime::from_unix_timestamp(timestamp)
    {
        return format!(
            "until {} {:02}:{:02}:{:02} UTC",
            utc.date(),
            utc.hour(),
            utc.minute(),
            utc.second()
        );
    }
    "for the rate limit to reset".into()
}

fn decode<T: serde::de::DeserializeOwned>(response: &Response) -> Result<T, Error> {
    serde_json::from_slice(&response.body).map_err(|error| {
        if error.is_data() {
            Error::Data(error)
        } else {
            Error::Json(error)
        }
    })
}

pub(crate) struct IssueRef {
    id: String,
    event: Option<String>,
}

pub(crate) fn short_id(value: &str) -> bool {
    value.rsplit_once('-').is_some_and(|(project, number)| {
        slug(project) && !number.is_empty() && number.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

pub(crate) fn number(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

impl IssueRef {
    pub fn parse(config: &Config, input: &str) -> Result<Self, Error> {
        if short_id(input) || number(input) {
            return Ok(Self {
                id: input.to_owned(),
                event: None,
            });
        }
        let uri = input
            .split('#')
            .next()
            .unwrap_or("")
            .parse::<Uri>()
            .map_err(|source| Error::Reference(Some(source)))?;
        if uri.scheme_str() != Some("https")
            || !uri
                .authority()
                .is_some_and(|a| a.as_str().eq_ignore_ascii_case(config.host))
        {
            return Err(Error::Reference(None));
        }
        let segments: Vec<_> = uri.path().trim_end_matches('/').split('/').collect();
        let rest = match segments.as_slice() {
            ["", "organizations", org, "issues", rest @ ..] if *org == config.org => rest,
            ["", "issues", rest @ ..] if config.host.split('.').next() == Some(config.org) => rest,
            _ => return Err(Error::Reference(None)),
        };
        let (id, mut event) = match rest {
            [id] => (*id, None),
            [id, "events", event] => (*id, Some(*event)),
            _ => return Err(Error::Reference(None)),
        };
        for pair in uri.query().unwrap_or("").split('&') {
            if let Some(("eventId" | "event", value)) = pair.split_once('=')
                && event.replace(value).is_some_and(|old| old != value)
            {
                return Err(Error::Reference(None));
            }
        }
        if !number(id)
            || event.is_some_and(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(Error::Reference(None));
        }
        Ok(Self {
            id: id.to_owned(),
            event: event.map(str::to_owned),
        })
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Decimal {
    Integer(u64),
    String(String),
}

impl Decimal {
    fn value<E: serde::de::Error>(self) -> Result<u64, E> {
        match self {
            Self::Integer(n) => Ok(n),
            Self::String(s) => s.parse().map_err(E::custom),
        }
    }
}

fn decimal<'de, D: serde::Deserializer<'de>>(de: D) -> Result<u64, D::Error> {
    Decimal::deserialize(de)?.value()
}

fn optional_decimal<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<u64>, D::Error> {
    Option::<Decimal>::deserialize(de)?
        .map(Decimal::value)
        .transpose()
}

#[derive(Deserialize)]
pub(crate) struct Project {
    #[serde(deserialize_with = "decimal")]
    pub id: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Issue {
    #[serde(deserialize_with = "decimal")]
    pub id: u64,
    pub project: Project,
    pub short_id: Option<String>,
    pub platform: Option<String>,
    pub culprit: Option<String>,
    pub metadata: Option<Metadata>,
    pub status: Option<String>,
    #[serde(default, deserialize_with = "optional_decimal")]
    pub count: Option<u64>,
    pub user_count: Option<u64>,
    pub first_seen: Option<String>,
    pub last_seen: Option<String>,
    pub lifetime: Option<Lifetime>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Lifetime {
    pub first_seen: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct Metadata {
    pub r#type: Option<String>,
    pub filename: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum EnvironmentError {
    #[error("is missing")]
    Missing,
    #[error("does not match")]
    Mismatch,
}

pub(crate) enum Event {
    Absent,
    Hidden(EnvironmentError),
    Found(EventData),
}

#[derive(Deserialize)]
pub(crate) struct EventData {
    pub platform: Option<String>,
    environment: Option<String>,
    #[serde(default)]
    tags: Vec<Value>,
    pub release: Option<Value>,
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Entry {
    Exception {
        data: StackValues,
    },
    Threads {
        data: StackValues,
    },
    Stacktrace {
        data: Stack,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct StackValues {
    values: Vec<StackValue>,
}

#[derive(Deserialize)]
struct StackValue {
    stacktrace: Option<Stack>,
}

#[derive(Deserialize)]
struct Stack {
    frames: Vec<Frame>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Frame {
    #[serde(default)]
    pub platform: Value,
    pub filename: Option<String>,
    pub line_no: Option<u64>,
    pub function: Option<String>,
    pub in_app: Option<bool>,
}

#[derive(Clone, Copy)]
enum FrameSource {
    Event,
    Threads,
}

impl EventData {
    pub fn newest_frames(&self) -> impl Iterator<Item = &Frame> + Clone {
        let frames = self.frames(FrameSource::Event);
        if frames.clone().next().is_some() {
            frames
        } else {
            self.frames(FrameSource::Threads)
        }
    }

    fn frames(&self, source: FrameSource) -> impl Iterator<Item = &Frame> + Clone {
        self.entries
            .iter()
            .flat_map(move |entry| {
                let (values, stack) = match (source, entry) {
                    (FrameSource::Event, Entry::Exception { data })
                    | (FrameSource::Threads, Entry::Threads { data }) => {
                        (data.values.as_slice(), None)
                    }
                    (FrameSource::Event, Entry::Stacktrace { data }) => (&[][..], Some(data)),
                    (FrameSource::Event, Entry::Threads { .. })
                    | (FrameSource::Threads, Entry::Exception { .. } | Entry::Stacktrace { .. })
                    | (_, Entry::Other) => (&[][..], None),
                };
                values
                    .iter()
                    .filter_map(|e| e.stacktrace.as_ref())
                    .chain(stack)
            })
            .flat_map(|stack| &stack.frames)
            .rev()
    }

    pub fn tags<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.tags
            .iter()
            .filter(move |tag| tag["key"] == key)
            .filter_map(|tag| tag["value"].as_str())
    }
}
