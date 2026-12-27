use std::io::Write;

use crate::List;
use crate::api::{Config, Error, Event, EventData, Issue, short_id, slug};
use dekopon_provider_sdk::provider::Stdout;
use serde_json::Value;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const HIDDEN: &str = "Message not shown: it may hold personal data. Open the link to read it.";
const NO_FILE: &str = "file not shown";

fn name(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn ruby_name(s: &str) -> bool {
    let class = match s.split_once('#') {
        Some((class, method)) if name(method) => class,
        Some(_) => return false,
        None => s,
    };
    class.split("::").all(name)
}

fn code_type(s: &str) -> bool {
    s.split("::").all(name) || s.split('.').all(name)
}

fn source_file(platform: Option<&str>, file: &str) -> bool {
    let mut parts = file.rsplit('/');
    let Some((stem, ext)) = parts.next().and_then(|base| base.rsplit_once('.')) else {
        return false;
    };
    matches!(
        (platform, ext),
        (Some("ruby"), "rb" | "erb" | "rake") | (Some("python"), "py")
    ) && stem.split('.').all(slug)
        && parts.all(slug)
}

impl Issue {
    fn place(&self) -> &str {
        let platform = self.platform.as_deref();
        match self.culprit.as_deref() {
            None | Some("") => self
                .metadata
                .as_ref()
                .and_then(|m| m.filename.as_deref())
                .filter(|file| source_file(platform, file))
                .unwrap_or(NO_FILE),
            Some(s) if platform == Some("ruby") && ruby_name(s) => s,
            Some(s) if platform == Some("python") && name(s) => s,
            Some(_) => NO_FILE,
        }
    }

    fn summary(&self, out: &mut Stdout, config: &Config) -> Result<(), Error> {
        let id = self
            .short_id
            .as_deref()
            .filter(|s| short_id(s))
            .unwrap_or("ID not given");
        let kind = self
            .metadata
            .as_ref()
            .and_then(|m| m.r#type.as_deref())
            .filter(|s| code_type(s))
            .unwrap_or("type not given");
        let events = self.count.map_or_else(|| "?".into(), |n| n.to_string());
        let people = self
            .user_count
            .map_or_else(|| "?".into(), |n| n.to_string());
        let event_label = if self.count == Some(1) {
            "event"
        } else {
            "events"
        };
        let people_label = if self.user_count == Some(1) {
            "person"
        } else {
            "people"
        };
        writeln!(
            out,
            "{id} {kind} at {} | {events} {event_label}, {people} {people_label} | first {} last {} | {}",
            self.place(),
            timestamp(self.first_seen.as_deref()),
            timestamp(self.last_seen.as_deref()),
            config.link(self)
        )?;
        Ok(())
    }
}

fn timestamp(value: Option<&str>) -> &str {
    value
        .filter(|s| !s.contains(char::is_control) && OffsetDateTime::parse(s, &Rfc3339).is_ok())
        .unwrap_or("?")
}

pub(crate) fn list(
    out: &mut Stdout,
    config: &Config,
    options: &List,
    issues: Vec<Issue>,
    more: bool,
) -> Result<(), Error> {
    let matching = issues
        .iter()
        .filter(|issue| issue.project.id == config.project);
    let count = matching.clone().count();
    let dropped = issues.len() - count;
    let shown = count.min(options.limit.into());
    let tail = if more || issues.len() > options.limit.into() {
        " (more available)"
    } else {
        ""
    };
    let scope = if options.new { "new " } else { "" };
    let noun = if shown == 1 { "error" } else { "errors" };
    writeln!(
        out,
        "{} | {} | {shown} {scope}{noun} shown{tail}",
        options.since, config.environment
    )?;
    if dropped > 0 {
        writeln!(out, "Skipped {dropped} outside the configured project.")?;
    }
    for issue in matching.take(shown) {
        issue.summary(out, config)?;
    }
    writeln!(out, "{HIDDEN}")?;
    Ok(())
}

pub(crate) fn detail(
    out: &mut Stdout,
    config: &Config,
    issue: &Issue,
    event: Event,
) -> Result<(), Error> {
    issue.summary(out, config)?;
    let status = issue
        .status
        .as_deref()
        .filter(|s| matches!(*s, "unresolved" | "resolved" | "ignored" | "muted"))
        .unwrap_or("unknown");
    writeln!(out, "Status {status} | environment {}", config.environment)?;
    match event {
        Event::Absent => writeln!(
            out,
            "No event found in {}. Check the issue link.",
            config.environment
        )?,
        Event::Hidden(reason) => {
            writeln!(
                out,
                "Event hidden because its environment {reason}. For the latest in {}, run sentry issue {}.",
                config.environment, issue.id
            )?;
        }
        Event::Found(data) => {
            let release = data
                .release
                .as_ref()
                .and_then(|r| r.as_str().or_else(|| r["version"].as_str()))
                .or_else(|| data.tags("release").next())
                .filter(|s| release_id(s))
                .unwrap_or("not given");
            writeln!(out, "Release {release}")?;
            frames(out, &data)?;
        }
    }
    writeln!(out, "{HIDDEN}")?;
    Ok(())
}

fn release_id(value: &str) -> bool {
    let version = match value.split_once('@') {
        None => value,
        Some((package, version)) => {
            if !package.split('.').all(slug) {
                return false;
            }
            let core = version.split(['+', '-']).next().unwrap_or("");
            let mut numbers = core.strip_prefix('v').unwrap_or(core).split('.');
            if !(0..3).all(|_| numbers.next().is_some_and(crate::api::number))
                || numbers.next().is_some()
            {
                return false;
            }
            version
        }
    };
    !version.is_empty()
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
}

fn frames(out: &mut Stdout, event: &EventData) -> Result<(), Error> {
    let newest = event.newest_frames();
    let in_app = newest.clone().any(|frame| frame.in_app == Some(true));
    if !in_app {
        writeln!(
            out,
            "No frames marked in-app. Showing up to five newest frames."
        )?;
    }
    for frame in newest
        .filter(|frame| !in_app || frame.in_app == Some(true))
        .take(if in_app { 15 } else { 5 })
    {
        let platform = match &frame.platform {
            Value::Null => event.platform.as_deref(),
            explicit => explicit.as_str(),
        };
        let file = frame
            .filename
            .as_deref()
            .filter(|s| source_file(platform, s))
            .unwrap_or(NO_FILE);
        write!(out, "{file}")?;
        if let Some(line) = frame.line_no {
            write!(out, ":{line}")?;
        }
        if let Some(function) = frame.function.as_deref().filter(|s| {
            let base = s.strip_suffix(['!', '?', '=']).unwrap_or(s);
            ruby_name(base) || code_type(base) || matches!(*s, "<module>" | "<lambda>")
        }) {
            write!(out, " {function}")?;
        }
        writeln!(out)?;
    }
    Ok(())
}
