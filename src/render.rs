use std::borrow::Cow;
use std::io::Write;

use crate::List;
use crate::api::{Config, Coverage, Error, Event, EventData, Issue, number, short_id, slug};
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

fn function_label(s: &str) -> bool {
    if matches!(
        s,
        "<main>"
            | "<module>"
            | "<lambda>"
            | "<listcomp>"
            | "<dictcomp>"
            | "<setcomp>"
            | "<genexpr>"
    ) {
        return true;
    }
    let base = s.strip_suffix(['!', '?', '=']).unwrap_or(s);
    if let Some(method) = base
        .strip_prefix("block in ")
        .or_else(|| base.strip_prefix("rescue in "))
    {
        return ruby_name(method);
    }
    ruby_name(base) || base.split(".<locals>.").all(code_type)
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

// Keep the end of a validated identifier or path so it can still be found in source.
fn abbreviate(text: &str, budget: usize) -> Cow<'_, str> {
    if text.len() <= budget {
        return Cow::Borrowed(text);
    }
    let start = text.len() - budget.saturating_sub(3);
    Cow::Owned(format!("...{}", &text[text.ceil_char_boundary(start)..]))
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

    fn summary(&self, config: &Config, dates: &str) -> String {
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
        let facts = format!(
            " | {events} {event_label}, {people} {people_label} | {dates} | {}",
            config.link(self)
        );
        let label = format!("{} {} at ", abbreviate(id, 40), abbreviate(kind, 48));
        // Leave room for the window, pagination and privacy notice around ten rows.
        let room = 278usize
            .saturating_sub(label.len() + facts.len())
            .max(NO_FILE.len());
        format!("{label}{}{facts}", abbreviate(self.place(), room))
    }
}

fn timestamp(value: Option<&str>) -> &str {
    value
        .filter(|s| {
            s.len() <= 35
                && !s.contains(char::is_control)
                && OffsetDateTime::parse(s, &Rfc3339).is_ok()
        })
        .unwrap_or("?")
}

fn list_timestamp(value: Option<&str>) -> Cow<'_, str> {
    let text = timestamp(value);
    let Some((seconds, fraction)) = text.split_once('.') else {
        return Cow::Borrowed(text);
    };
    // The parser also accepts a dot between date and time.
    if seconds.len() != "YYYY-MM-DDTHH:MM:SS".len() {
        return Cow::Borrowed("?");
    }
    let zone = fraction.trim_start_matches(|c: char| c.is_ascii_digit());
    Cow::Owned(format!("{seconds}{zone}"))
}

pub(crate) fn list(
    out: &mut Stdout,
    config: &Config,
    options: &List,
    mut issues: Vec<Issue>,
    coverage: Coverage,
) -> Result<(), Error> {
    issues.sort_by_key(|issue| std::cmp::Reverse((issue.user_count, issue.count)));
    let matching = issues
        .iter()
        .filter(|issue| issue.project.id == config.project);
    let count = matching.clone().count();
    let dropped = issues.len() - count;
    let shown = count.min(options.limit.into());
    let (total, more) = match coverage {
        Coverage::Exact(n) => (format!(" of {n}"), n > issues.len()),
        Coverage::AtLeast(n) => (format!(" of at least {n}"), n > issues.len()),
        Coverage::More => (String::new(), true),
        Coverage::Unknown => (String::new(), false),
    };
    let scope = if options.new { "new " } else { "" };
    writeln!(
        out,
        "{} | {} | {scope}errors | {shown}{total} shown\nRanked by people affected. Ties show most events first among fetched errors.",
        options.since, config.environment
    )?;
    if more || count > shown {
        let max = List::MAX_LIMIT;
        let new = if options.new { " --new" } else { "" };
        let since = &options.since;
        let next = if options.limit < max {
            format!("Run sentry issues --since {since}{new} --limit {max}")
        } else if since != "1h" {
            format!("Narrow the search with sentry issues --since 1h{new} --limit {max}")
        } else {
            format!("Already at maximum --limit {max} and minimum --since 1h.")
        };
        writeln!(out, "More available. {next}")?;
    }
    if dropped > 0 {
        writeln!(out, "Skipped {dropped} outside the configured project.")?;
    }
    for issue in matching.take(shown) {
        let lifetime = issue
            .lifetime
            .as_ref()
            .and_then(|l| l.first_seen.as_deref())
            .map_or_else(String::new, |s| {
                format!("lifetime first {} | ", list_timestamp(Some(s)))
            });
        let dates = format!(
            "{lifetime}first in window {} last {}",
            list_timestamp(issue.first_seen.as_deref()),
            list_timestamp(issue.last_seen.as_deref())
        );
        writeln!(out, "{}", issue.summary(config, &dates))?;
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
    let dates = format!(
        "first {} last {}",
        timestamp(issue.first_seen.as_deref()),
        timestamp(issue.last_seen.as_deref())
    );
    let summary = issue.summary(config, &dates);
    let status = issue
        .status
        .as_deref()
        .filter(|s| matches!(*s, "unresolved" | "resolved" | "ignored" | "muted"))
        .unwrap_or("unknown");
    let mut detail = Vec::new();
    writeln!(
        detail,
        "Issue totals | {summary}\nStatus {status} | environment {}",
        config.environment
    )?;
    match event {
        Event::Absent => writeln!(
            detail,
            "No event found in {}. Check the issue link.",
            config.environment
        )?,
        Event::Hidden(reason) => {
            writeln!(
                detail,
                "Event hidden because its environment {reason}. For the latest in {}, run sentry issue {}.",
                config.environment, issue.id
            )?;
        }
        Event::Found(data) => {
            let release = data
                .release
                .as_ref()
                .and_then(|r| r.as_str().or_else(|| r["version"].as_str()))
                .or_else(|| data.tags("release").next());
            let shown = match release {
                Some(id) if release_id(id) => id,
                Some(_) => "not shown",
                None => "not given",
            };
            writeln!(detail, "Release {shown}")?;
            frames(&mut detail, &data)?;
        }
    }
    writeln!(detail, "{HIDDEN}")?;
    out.write_all(&detail)?;
    Ok(())
}

fn release_id(value: &str) -> bool {
    if value.len() > 128 {
        return false;
    }
    let version = match value.split_once('@') {
        Some((package, version)) if package.split('.').all(|part| slug(part) && !number(part)) => {
            version
        }
        Some(_) => return false,
        None => value,
    };
    if (7..=64).contains(&version.len()) && version.bytes().all(|b| b.is_ascii_hexdigit()) {
        return true;
    }
    let version = match version.split_once('+') {
        Some((version, build)) if slug(build) => version,
        Some(_) => return false,
        None => version,
    };
    // A dotted prerelease after a package name can turn the whole label into an email address.
    let core = match version.split_once('-') {
        Some((core, suffix)) => {
            if !slug(suffix)
                && !suffix
                    .split_once('.')
                    .is_some_and(|(label, n)| slug(label) && number(n))
            {
                return false;
            }
            core
        }
        None => version,
    };
    let mut parts = core.strip_prefix('v').unwrap_or(core).split('.');
    (0..3).all(|_| parts.next().is_some_and(number)) && parts.next().is_none()
}

fn frames(out: &mut Vec<u8>, event: &EventData) -> Result<(), Error> {
    const LIMIT: usize = 1500 - HIDDEN.len() - 1;
    let newest = event.newest_frames();
    let in_app = newest.clone().any(|frame| frame.in_app == Some(true));
    let eligible = newest.filter(|frame| !in_app || frame.in_app == Some(true));
    let total = eligible.clone().count();
    if total == 0 {
        writeln!(out, "This event has no stack frames.")?;
        return Ok(());
    }
    if !in_app {
        writeln!(
            out,
            "No frames marked in-app. Showing up to five newest frames."
        )?;
    }
    let mut starts = Vec::new();
    for frame in eligible.take(if in_app { 15 } else { 5 }) {
        let platform = match &frame.platform {
            Value::Null => event.platform.as_deref(),
            explicit => explicit.as_str(),
        };
        let file = frame
            .filename
            .as_deref()
            .filter(|s| source_file(platform, s))
            .unwrap_or(NO_FILE);
        let line = frame.line_no.map_or_else(String::new, |n| format!(":{n}"));
        let function = frame
            .function
            .as_deref()
            .filter(|s| function_label(s))
            .map_or_else(String::new, |s| format!(" {}", abbreviate(s, 64)));
        let row = format!("{}{line}{function}\n", abbreviate(file, 128));
        if out.len() + row.len() >= LIMIT {
            break;
        }
        starts.push(out.len());
        out.extend_from_slice(row.as_bytes());
    }
    while starts.len() < total {
        let omitted = total - starts.len();
        let noun = if omitted == 1 { "frame" } else { "frames" };
        let note = format!("{omitted} older {noun} not shown.\n");
        if out.len() + note.len() >= LIMIT
            && let Some(start) = starts.pop()
        {
            out.truncate(start);
            continue;
        }
        out.extend_from_slice(note.as_bytes());
        break;
    }
    Ok(())
}
