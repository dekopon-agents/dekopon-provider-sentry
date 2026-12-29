use dekopon_broker_host::{HttpHostCeilings, HttpRequest, RequestRules};
use dekopon_provider_sdk::{
    CommandRunOutcome, EffectKind,
    provider::{self, Header, Request, Response},
};
use dekopon_provider_sdk_testkit::{ComponentOutput, Harness, conformance};
use dekopon_sentry_provider::Sentry;
use serde_json::{Value, json};
use std::path::PathBuf;

const HOST: &str = "sample.example.invalid";
const ROOT: &str = "/api/0/organizations/sample/issues/";
const LINK: &str = "https://sample.example.invalid/organizations/sample/issues/123/";
const LIST: &str = "?project=7&environment=production&statsPeriod=24h&sort=user&limit=10&query=is%3Aunresolved%20issue.category%3Aerror";
const ISSUE: &str = "123/?environment=production";
const LATEST: &str = "123/events/latest/?environment=production";
const HIDDEN: &str = "Message not shown: it may hold personal data. Open the link to read it.";
const RANK: &str = "Ranked by people affected. Ties show most events first among fetched errors.";

fn component() -> PathBuf {
    std::env::var_os("DEKOPON_PROVIDER_COMPONENT")
        .expect("build and set DEKOPON_PROVIDER_COMPONENT")
        .into()
}

fn settings() -> Value {
    settings_for(HOST, "sample")
}

fn settings_for(host: &str, organization: &str) -> Value {
    json!({"apiHost": host, "organization":organization, "projectId":7, "environment":"production"})
}

fn propose(args: &[&str]) -> CommandRunOutcome {
    provider::command::<Sentry>(
        &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        false,
    )
}

fn run(args: &[&str], exchanges: Vec<(&str, Response)>) -> ComponentOutput {
    run_at(HOST, "sample", args, exchanges)
}

fn run_at(
    host: &str,
    organization: &str,
    args: &[&str],
    exchanges: Vec<(&str, Response)>,
) -> ComponentOutput {
    let CommandRunOutcome::Proposed {
        capability,
        input,
        secret_use: None,
        ..
    } = propose(args)
    else {
        panic!("no proposal for {args:?}")
    };
    let expected = exchanges.len();
    let root = format!("/api/0/organizations/{organization}/issues/");
    let harness = Harness::<Sentry>::get(component())
        .settings(settings_for(host, organization))
        .http_sequence(
            host,
            exchanges.into_iter().map(|(suffix, response)| {
                (
                    Request::new("GET", format!("{root}{suffix}")).unwrap(),
                    response,
                )
            }),
        );
    let requests = harness.requests();
    let result = harness.call(&capability.to_string(), input).unwrap();
    assert_eq!(requests().len(), expected);
    assert_eq!(result.http_calls.len(), expected);
    for request in requests() {
        assert!(request.guest.headers.is_empty());
    }
    assert!(!result.stderr.contains("PRIVATE"), "{}", result.stderr);
    assert!(!String::from_utf8_lossy(&result.stdout).contains("PRIVATE"));
    result
}

fn success(result: ComponentOutput) -> String {
    assert_eq!(result.status, 0, "{}", result.stderr);
    assert!(result.stderr.is_empty(), "{}", result.stderr);
    let output = String::from_utf8(result.stdout).unwrap();
    assert_eq!(output.matches(HIDDEN).count(), 1);
    assert!(output.ends_with(&format!("{HIDDEN}\n")));
    output
}

fn response(value: Value) -> Response {
    Response {
        status: 200,
        headers: vec![],
        body: serde_json::to_vec(&value).unwrap(),
    }
}

fn failure(status: u16) -> Response {
    Response {
        status,
        headers: vec![],
        body: b"<html>PRIVATE_error_page</html>".to_vec(),
    }
}

fn issue() -> Value {
    json!({
        "id":"123", "project":{"id":"7"}, "shortId":"APP-1A", "platform":"ruby",
        "metadata":{"type":"NoMethodError","filename":"app/models/cart.rb"},
        "culprit":"Shop::Cart#total", "status":"unresolved",
        "count":"86", "userCount":21, "lifetime":{"count":"990", "userCount":301},
        "firstSeen":"2026-03-01T04:05:06Z", "lastSeen":"2026-03-02T03:04:05.001Z",
        "permalink":"https://example.invalid/PRIVATE_link"
    })
}

fn frame() -> Value {
    json!({"inApp":true,"filename":"app/models/cart.rb","lineNo":42,"function":"total"})
}

fn event(frames: Value) -> Value {
    json!({"platform":"ruby", "tags":[{"key":"environment","value":"production"}],
        "release":{"version":"a1b2c3d"},
        "entries":[{"type":"exception","data":{"values":[{"stacktrace":{"frames":frames}}]}}]})
}

fn list(issues: Value) -> String {
    success(run(&["issues"], vec![(LIST, response(issues))]))
}

fn detail(issue: Value, event: Value) -> String {
    success(run(
        &["issue", "123"],
        vec![(ISSUE, response(issue)), (LATEST, response(event))],
    ))
}

#[test]
fn component_matches_read_only_manifest_and_help() {
    conformance::<Sentry>(component()).unwrap();
    let manifest = provider::manifest::<Sentry>().unwrap();
    assert_eq!(
        manifest
            .capabilities
            .iter()
            .map(|c| c.id.to_string())
            .collect::<Vec<_>>(),
        ["sentry.issues.list", "sentry.issue.read"]
    );
    for c in manifest.capabilities {
        assert_eq!(c.effect, EffectKind::ReadOnly);
    }
    for args in [&["--help"][..], &["issues", "--help"], &["issue", "--help"]] {
        let CommandRunOutcome::Rendered {
            stdout, status: 0, ..
        } = propose(args)
        else {
            panic!("no help")
        };
        println!("{stdout}");
        if args.len() == 1 {
            for text in [
                "sentry issues --since 24h",
                "sentry issue APP-42",
                "one GET",
                "two GETs",
            ] {
                assert!(stdout.contains(text));
            }
        } else if args[0] == "issues" {
            let skill = include_str!("../skills/sentry/SKILL.md");
            let dates = ["first in window", "lifetime first", "whole seconds"];
            let ranking = ["people affected", "most events first"];
            let coverage = ["--limit 25", "--since 1h", "total"];
            for text in dates.into_iter().chain(ranking).chain(coverage) {
                assert!(stdout.contains(text), "{text}");
                assert!(skill.contains(text), "{text}");
            }
        }
    }
}

#[test]
fn list_sends_one_bounded_query_and_reports_extra_rows_and_projects() {
    let query = "?project=7&environment=production&statsPeriod=14d&sort=user&limit=1&query=is%3Aunresolved%20issue.category%3Aerror%20firstSeen%3A-14d";
    let mut other = issue();
    other["project"]["id"] = json!(8);
    other["shortId"] = json!("PRIVATE-1");
    let mut second = issue();
    second["shortId"] = json!("APP-2");
    let result = run(
        &["issues", "--since", "14d", "--new", "--limit", "1"],
        vec![(query, response(json!([other, issue(), second])))],
    );
    let output = success(result);
    assert_eq!(
        output,
        format!(
            "14d | production | new errors | 1 shown\n{RANK}\nMore available. Run sentry issues --since 14d --new --limit 25\nSkipped 1 outside the configured project.\nAPP-1A NoMethodError at Shop::Cart#total | 86 events, 21 people | first in window 2026-03-01T04:05:06Z last 2026-03-02T03:04:05Z | {LINK}\n{HIDDEN}\n"
        )
    );
}

#[test]
fn list_keeps_the_full_ruby_method_beside_all_three_dates() {
    let mut item = issue();
    item["id"] = json!("1234567890");
    item["shortId"] = json!("PAYMENTS-ABC");
    item["culprit"] = json!("Billing::Subscriptions::PaymentProcessor#capture_charge");
    item["count"] = json!("129");
    item["userCount"] = json!(12);
    item["lifetime"]["firstSeen"] = json!("2026-01-01T02:03:04.000000Z");
    item["firstSeen"] = json!("2026-01-02T12:13:14.123456Z");
    item["lastSeen"] = json!("2026-01-03T02:03:04.999999Z");
    let output = success(run_at(
        "err.test",
        "example",
        &["issues"],
        vec![(LIST, response(json!([item])))],
    ));
    let row = output.lines().nth(2).unwrap();
    assert_eq!(
        row,
        "PAYMENTS-ABC NoMethodError at Billing::Subscriptions::PaymentProcessor#capture_charge \
         | 129 events, 12 people | lifetime first 2026-01-01T02:03:04Z \
         | first in window 2026-01-02T12:13:14Z last 2026-01-03T02:03:04Z \
         | https://err.test/organizations/example/issues/1234567890/"
    );
    assert!(row.len() <= 278);
}

#[test]
fn list_keeps_offsets_and_hides_malformed_dates() {
    let mut item = issue();
    item["lifetime"]["firstSeen"] = json!("2026-01-01T02:03:04.PRIVATEZ");
    item["firstSeen"] = json!("2026-02-30T12:13:14.123456Z");
    item["lastSeen"] = json!("2026-03-02T03:04:05.999-03:30");
    let mut window = issue();
    window.as_object_mut().unwrap().remove("lifetime");
    window["firstSeen"] = json!("2026-03-01T04:05:06.010+05:30");
    window["lastSeen"] = json!("2026-03-02T03:04:05.001ZPRIVATE");
    let mut malformed = issue();
    malformed["firstSeen"] = json!("2026-03-01.04:05:06Z");
    let output = list(json!([item, window, malformed]));
    assert!(
        output.contains("lifetime first ? | first in window ? last 2026-03-02T03:04:05-03:30 |")
    );
    assert!(output.contains("21 people | first in window 2026-03-01T04:05:06+05:30 last ? |"));
    assert!(output.contains("first in window ? last 2026-03-02T03:04:05Z |"));
}

#[test]
fn list_breaks_people_ties_by_events_and_distinguishes_lifetime() {
    let mut busy = issue();
    busy["count"] = json!("120");
    busy["lifetime"]["firstSeen"] = json!("2025-01-02T03:04:05Z");
    let mut widespread = issue();
    widespread["count"] = json!(2);
    widespread["userCount"] = json!(32);
    let mut page = response(json!([issue(), busy, widespread]));
    page.headers.push(Header::text("X-Hits", "3").unwrap());
    let output = success(run(&["issues", "--since", "24h"], vec![(LIST, page)]));
    assert!(output.starts_with("24h | production | errors | 3 of 3 shown\n"));
    assert!(!output.contains("More available"));
    let rows: Vec<_> = output.lines().skip(2).collect();
    assert!(rows[0].contains("2 events, 32 people"));
    assert!(rows[1].contains("120 events, 21 people | lifetime first 2025-01-02T03:04:05Z"));
    assert!(rows[1].contains("first in window 2026-03-01T04:05:06Z"));
    assert!(rows[2].contains("86 events, 21 people"));
}

#[test]
fn cut_lists_report_totals_and_the_remaining_options() {
    let cut = |since: &str, limit: &str, hits: &str| {
        let query = LIST
            .replace("24h", since)
            .replace("limit=10", &format!("limit={limit}"));
        let mut page = response(json!(vec![issue(); limit.parse().unwrap()]));
        page.headers.push(Header::text("x-hits", hits).unwrap());
        page.headers
            .push(Header::text("X-Max-Hits", "500").unwrap());
        let args = ["issues", "--since", since, "--limit", limit];
        success(run(&args, vec![(&query, page)]))
    };
    let default = cut("24h", "10", "37");
    assert!(default.starts_with("24h | production | errors | 10 of 37 shown\n"));
    assert!(default.contains("More available. Run sentry issues --since 24h --limit 25"));
    let capped = cut("2h", "25", "500");
    assert!(capped.contains("25 of at least 500 shown"));
    assert!(capped.contains("Narrow the search with sentry issues --since 1h --limit 25"));
    let shortest = cut("1h", "25", "37");
    assert!(
        shortest.contains("More available. Already at maximum --limit 25 and minimum --since 1h.")
    );
}

#[test]
fn links_short_ids_and_numbers_open_the_same_issue() {
    let expected = detail(issue(), event(json!([frame()])));
    for reference in [
        LINK,
        "https://sample.example.invalid/issues/123/?project=8&environment=staging",
        "APP-1A",
    ] {
        let path = if reference == "APP-1A" {
            "APP-1A/?environment=production"
        } else {
            ISSUE
        };
        assert_eq!(
            success(run(
                &["issue", reference],
                vec![
                    (path, response(issue())),
                    (LATEST, response(event(json!([frame()]))))
                ]
            )),
            expected
        );
    }
    assert!(expected.contains(
        "Status unresolved | environment production\nRelease a1b2c3d\napp/models/cart.rb:42 total\n"
    ));
    assert!(expected.contains("Issue totals | APP-1A NoMethodError at Shop::Cart#total | 86 events, 21 people | first 2026-03-01T04:05:06Z last 2026-03-02T03:04:05.001Z"));
    assert!(expected.contains(LINK));
}

#[test]
fn messages_and_personal_fields_never_reach_either_stream() {
    for (kind, message) in [
        (
            "AttributeError",
            "'NoneType' object has no attribute 'PRIVATE_mail@example.invalid'",
        ),
        (
            "AttributeError",
            "'NoneType' object has no attribute 'PRIVATE_name'",
        ),
        ("NoMethodError", "undefined method 'PRIVATE_method' for nil"),
        (
            "NoMethodError",
            "undefined method for #<Record name: PRIVATE_record>",
        ),
        ("NameError", "uninitialized constant PRIVATE_constant"),
        ("TypeError", "no implicit conversion of PRIVATE_type"),
        ("RecordNotFound", "RecordNotFound: PRIVATE_id"),
        (
            "ActiveRecord::RecordNotFound",
            "RecordNotFound: PRIVATE_record_id",
        ),
        ("PRIVATE_bad@example.invalid", "PRIVATE_message"),
    ] {
        let mut item = issue();
        item["metadata"]["type"] = json!(kind);
        item["metadata"]["value"] = json!(format!("PRIVATE_metadata {message}"));
        item["title"] = json!(format!("PRIVATE_title {message}"));
        item["assignedTo"] = json!({"name":"PRIVATE_assignee"});
        let mut own = frame();
        own["vars"] = json!({"param":"PRIVATE_local"});
        own["context"] = json!([[42, "PRIVATE_source"]]);
        own["absPath"] = json!("PRIVATE_absolute");
        let mut data = event(json!([own]));
        data["user"] =
            json!({"name":"PRIVATE_user","email":"PRIVATE_email","ip_address":"PRIVATE_address"});
        data["request"] =
            json!({"data":"PRIVATE_form","headers":["PRIVATE_header"],"cookies":"PRIVATE_cookie"});
        data["breadcrumbs"] = json!(["PRIVATE_breadcrumb"]);
        data["contexts"] = json!({"os":"PRIVATE_context"});
        data["extra"] = json!({"note":"PRIVATE_extra"});
        data["tags"]
            .as_array_mut()
            .unwrap()
            .push(json!({"key":"other","value":"PRIVATE_tag"}));
        data["title"] = json!(format!("PRIVATE_event_title {message}"));
        data["message"] = json!(message);
        data["metadata"] = json!({"type":kind,"value":format!("PRIVATE_event_metadata {message}")});
        data["entries"][0]["data"]["values"][0]["value"] =
            json!(format!("PRIVATE_exception {message}"));
        data["entries"][0]["data"]["values"][0]["type"] = json!(kind);
        data["entries"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"message","data":{"formatted":format!("PRIVATE_log {message}")}}));
        data["entries"].as_array_mut().unwrap().push(json!({"type":"request","data":{"data":"PRIVATE_entry_form","headers":"PRIVATE_entry_header","cookies":"PRIVATE_entry_cookie"}}));
        data["entries"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"breadcrumbs","data":{"values":["PRIVATE_entry_breadcrumb"]}}));
        for output in [list(json!([item])), detail(item, data)] {
            let expected = if kind.contains('@') {
                "type not given"
            } else {
                kind
            };
            assert!(output.contains(expected), "{output}");
            assert!(output.contains(LINK));
        }
    }
}

fn locations(item: Value, data: Value, place: &str, file: &str) {
    let listed = list(json!([item]));
    let opened = detail(item, data);
    for output in [&listed, &opened] {
        assert!(
            output.contains(&format!("NoMethodError at {place} |")),
            "{output}"
        );
        assert!(output.contains(LINK));
    }
    assert!(!listed.contains(":42 total"));
    assert!(opened.contains(&format!("\n{file}:42 total\n")), "{opened}");
}

#[test]
fn rejects_whole_paths_and_calls_without_salvaging_substrings() {
    for (index, template) in [
        "https://example.invalid/a/CODE/b?q=1",
        "/a/CODE/b",
        "https://example.invalid/a/CODE/b.js",
        "https://example.invalid/a/CODE/b.rb",
        "/a/CODE/b.rb",
        "a/CODE/b.rb?key=1",
        "a/CODE/../b.rb",
        "a//CODE/b.rb",
        "a.b/CODE/b.rb",
        "a/CODE/b..rb",
        "CODE/.rb",
        "a/CODE/b.rb\n",
        "a/%2e/CODE/b.rb",
        "a/CODE/b#part.rb",
    ]
    .iter()
    .enumerate()
    {
        let mut item = issue();
        item.as_object_mut().unwrap().remove("culprit");
        item["metadata"]["filename"] =
            json!(template.replace("CODE", &format!("PRIVATE_meta{index}")));
        locations(
            item,
            event(json!([frame()])),
            "file not shown",
            "app/models/cart.rb",
        );
        let mut own = frame();
        own["filename"] = json!(template.replace("CODE", &format!("PRIVATE_frame{index}")));
        locations(
            issue(),
            event(json!([own])),
            "Shop::Cart#total",
            "file not shown",
        );
    }
    for culprit in [
        "fn(/a/PRIVATE_abs/b)",
        "fn(a/PRIVATE_rel/b)",
        "PRIVATE_email@example.invalid",
        "PRIVATE_path/file.rb",
        "App::PRIVATE_class#bad#name",
        "PRIVATE_method()",
        "1PRIVATE_id",
        "PRIVATE_suffix!",
    ] {
        let mut item = issue();
        item["culprit"] = json!(culprit);
        locations(
            item,
            event(json!([frame()])),
            "file not shown",
            "app/models/cart.rb",
        );
    }
}

#[test]
fn file_platform_and_fallback_are_local_to_each_location() {
    for (language, file) in [
        ("ruby", "app/cart_2.rb"),
        ("ruby", "app/my-dir/show.html.erb"),
        ("ruby", "lib/tasks/totals.rake"),
        ("python", "src/pkg_1/calc.py"),
    ] {
        let mut item = issue();
        if language == "python" {
            item.as_object_mut().unwrap().remove("culprit");
        } else {
            item["culprit"] = json!("");
        }
        item["metadata"]["filename"] = json!(file);
        item["platform"] = json!(language);
        let mut own = frame();
        own["filename"] = json!(file);
        for platform in [None, Some(Value::Null), Some(json!(language))] {
            if let Some(value) = platform {
                own["platform"] = value;
            }
            let mut data = event(json!([own]));
            data["platform"] = json!(language);
            locations(item.clone(), data, file, file);
        }
    }
    for (platform, file) in [
        (json!("ruby"), "PRIVATE_py.py"),
        (json!("python"), "PRIVATE_rb.rb"),
        (json!("browser"), "PRIVATE_browser.rb"),
        (json!("unknown"), "PRIVATE_unknown.py"),
        (Value::Null, "PRIVATE_missing.rb"),
    ] {
        let mut item = issue();
        item["platform"] = platform.clone();
        item["culprit"] = Value::Null;
        item["metadata"]["filename"] = json!(file);
        let mut own = frame();
        own["filename"] = json!(file);
        let mut data = event(json!([own]));
        data["platform"] = platform;
        locations(item, data, "file not shown", "file not shown");
    }
    for (platform, file, expected) in [
        ("browser", "PRIVATE_override.rb", "file not shown"),
        ("unknown", "PRIVATE_unsupported.rb", "file not shown"),
        ("python", "pkg/cart.py", "pkg/cart.py"),
    ] {
        let mut own = frame();
        own["filename"] = json!(file);
        own["platform"] = json!(platform);
        locations(issue(), event(json!([own])), "Shop::Cart#total", expected);
    }
    let mut item = issue();
    item["platform"] = json!("python");
    item["culprit"] = json!("_calculate2");
    locations(
        item.clone(),
        event(json!([frame()])),
        "_calculate2",
        "app/models/cart.rb",
    );
    item["culprit"] = json!("PRIVATE_python#name");
    locations(
        item,
        event(json!([frame()])),
        "file not shown",
        "app/models/cart.rb",
    );
    let mut item = issue();
    item.as_object_mut().unwrap().remove("platform");
    let mut data = event(json!([frame()]));
    data.as_object_mut().unwrap().remove("platform");
    locations(item, data, "file not shown", "file not shown");
}

#[test]
fn refuses_other_destinations_before_http_and_wrong_project_before_event() {
    for reference in [
        "https://sample.example.invalid/organizations/other/issues/123/",
        "https://other.example.invalid/organizations/sample/issues/123/",
        "http://sample.example.invalid/organizations/sample/issues/123/",
        "https://sample.example.invalid@other.example.invalid/organizations/sample/issues/123/",
        "https://sample.example.invalid/organizations/sample/issues/123/events/../",
        "APP-1A?project=8",
        "123/../456",
        "",
    ] {
        let result = run(&["issue", reference], vec![]);
        assert!(result.stdout.is_empty());
        assert_ne!(result.status, 0);
        assert!(
            result
                .stderr
                .contains("configured Sentry host and organization")
        );
    }
    let mut other = issue();
    other["project"]["id"] = json!("8");
    let result = run(&["issue", "123"], vec![(ISSUE, response(other))]);
    assert!(result.stdout.is_empty());
    assert_eq!(result.status, 1);
    assert_eq!(
        result.stderr,
        "This issue is outside the configured project. Choose one from sentry issues.\n"
    );
}

#[test]
fn named_events_must_confirm_the_environment() {
    let path = "123/events/deadbeef/";
    for (tags, reason) in [
        (json!([]), "is missing"),
        (
            json!([{"key":"environment","value":"staging"}]),
            "does not match",
        ),
        (
            json!([{"key":"environment","value":"production"},{"key":"environment","value":"staging"}]),
            "does not match",
        ),
    ] {
        let mut data =
            event(json!([{"inApp":true,"filename":"PRIVATE_event.rb","function":"PRIVATE_fn"}]));
        data["tags"] = tags;
        data["release"]["version"] = json!("PRIVATE_release");
        let output = success(run(
            &["issue", &format!("{LINK}events/deadbeef/")],
            vec![(ISSUE, response(issue())), (path, response(data))],
        ));
        assert!(output.contains(&format!("Event hidden because its environment {reason}. For the latest in production, run sentry issue 123.")));
        assert!(!output.contains("Release"));
    }
    let mut data = event(json!([frame()]));
    data["release"] = Value::Null;
    data["tags"]
        .as_array_mut()
        .unwrap()
        .push(json!({"key":"release","value":"v1.2.3"}));
    let output = success(run(
        &["issue", &format!("{LINK}?eventId=deadbeef")],
        vec![(ISSUE, response(issue())), (path, response(data))],
    ));
    assert!(output.contains("Release v1.2.3\napp/models/cart.rb:42 total"));
}

#[test]
fn newest_project_frames_or_five_fallback_frames_fit_the_budget() {
    for (count, in_app, shown, note) in [
        (20, true, 15, "5 older frames not shown.\n"),
        (16, true, 15, "1 older frame not shown.\n"),
        (15, true, 15, ""),
        (8, false, 5, "3 older frames not shown.\n"),
    ] {
        let frames: Vec<_> = (1..=count)
            .map(|line| {
                json!({"filename":"app/services/checkout/payments.rb",
                    "inApp":in_app,"lineNo":line,"function":"total"})
            })
            .collect();
        let mut data = event(json!(&frames[..count - 1]));
        data["entries"].as_array_mut().unwrap().push(json!({
            "type":"stacktrace","data":{"frames":[frames[count-1]]}
        }));
        if in_app {
            data["entries"][1]["data"]["frames"]
                .as_array_mut()
                .unwrap()
                .push(json!({"inApp":false,"filename":"PRIVATE_library.rb"}));
        }
        let output = detail(issue(), data);
        assert!(output.len() < 1500);
        let expected: String = (1..=count)
            .rev()
            .take(shown)
            .map(|n| format!("app/services/checkout/payments.rb:{n} total\n"))
            .collect();
        assert_eq!(output.matches(" total\n").count(), shown);
        assert!(
            output.ends_with(&format!("{expected}{note}{HIDDEN}\n")),
            "{output}"
        );
        assert_eq!(output.contains("No frames marked in-app"), !in_app);
    }
    let ten = list(json!(vec![issue(); 10]));
    assert!(ten.len() < 3000);
    assert_eq!(ten.matches("APP-1A").count(), 10);
    assert!(!ten.contains("More available"));
}

#[test]
fn thread_frames_are_used_only_when_other_stacks_have_no_frames() {
    let frames: Vec<_> = (1..=16)
        .map(|line| json!({"inApp":true,"filename":"cart.rb","lineNo":line}))
        .collect();
    let mut data = event(json!([]));
    data["entries"] = json!([
        {"type":"message","data":{"formatted":"PRIVATE_message"}},
        {"type":"threads","data":{"values":[
            {"name":"PRIVATE_thread","stacktrace":{"frames":frames}},
            {"stacktrace":null},
            {"stacktrace":{"frames":[{"inApp":false,"filename":"PRIVATE_library.rb"}]}}
        ]}}
    ]);
    let output = detail(issue(), data.clone());
    assert!(output.contains("cart.rb:16\ncart.rb:15\n"), "{output}");
    assert!(output.ends_with(&format!("cart.rb:2\n1 older frame not shown.\n{HIDDEN}\n")));

    data["entries"][0] = event(json!([]))["entries"][0].take();
    assert_eq!(detail(issue(), data.clone()), output);
    let expected = detail(issue(), event(json!([frame()])));
    for primary in [
        event(json!([frame()]))["entries"][0].take(),
        json!({"type":"stacktrace","data":{"frames":[frame()]}}),
    ] {
        data["entries"][0] = primary;
        assert_eq!(detail(issue(), data.clone()), expected);
    }
}

#[test]
fn empty_stack_has_no_fallback_announcement() {
    let output = detail(issue(), event(json!([])));
    assert!(output.ends_with(&format!("This event has no stack frames.\n{HIDDEN}\n")));
    assert!(!output.contains("Showing"));
}

#[test]
fn long_locations_fit_without_losing_the_newest_frame_or_issue_links() {
    let mut item = issue();
    item["culprit"] = json!(format!("Shop::{}Cart#total", "Checkout::".repeat(16)));
    let ten = list(json!(vec![item.clone(); 10]));
    assert!(ten.len() < 3000);
    assert_eq!(ten.matches(LINK).count(), 10);
    assert_eq!(ten.matches("Cart#total").count(), 10);
    for row in ten.lines().skip(2).take(10) {
        assert!(row.len() <= 278);
        assert!(row.contains(" at ..."));
        assert!(row.contains("last 2026-03-02T03:04:05Z |"));
    }
    let frames: Vec<_> = (1..=58)
        .map(|line| {
            json!({
                "filename":"app/services/checkout/payments/authorize_payment_service.rb",
                "function":"authorize_payment_method", "lineNo":line, "inApp":true
            })
        })
        .collect();
    let complete = detail(item.clone(), event(json!(&frames[46..])));
    assert!(complete.len() < 1500);
    assert_eq!(complete.matches(" authorize_payment_method\n").count(), 12);
    assert!(!complete.contains("older frame"));
    let output = detail(item, event(json!(frames)));
    assert!(output.len() < 1500);
    assert_eq!(output.matches(" authorize_payment_method\n").count(), 11);
    assert!(output.ends_with(&format!("47 older frames not shown.\n{HIDDEN}\n")));
    assert!(output.contains(
        "app/services/checkout/payments/authorize_payment_service.rb:58 authorize_payment_method"
    ));
    assert!(output.contains(LINK));
}

#[test]
fn recognized_stack_labels_survive_a_hidden_file() {
    let labels = [
        "block in total",
        "rescue in total",
        "<main>",
        "<listcomp>",
        "outer.<locals>.inner",
    ];
    let frames: Vec<_> = labels
        .iter()
        .copied()
        .chain([
            "block in PRIVATE@example.invalid",
            "<PRIVATE_text>",
            "outer.<locals>.PRIVATE()",
        ])
        .map(|function| json!({"inApp":true, "lineNo":42, "function":function}))
        .collect();
    let output = detail(issue(), event(json!(frames)));
    for label in labels {
        assert!(output.contains(&format!("file not shown:42 {label}\n")));
    }
}

#[test]
fn empty_page_next_link_and_missing_latest_are_distinct() {
    assert_eq!(
        list(json!([])),
        format!("24h | production | errors | 0 shown\n{RANK}\n{HIDDEN}\n")
    );
    let bad = Some("PRIVATE_bad");
    for (more, hits) in [(true, None), (false, None), (true, bad), (true, Some("1"))] {
        let mut page = response(json!([issue()]));
        if let Some(hits) = hits {
            page.headers.push(Header::text("X-Hits", hits).unwrap());
        }
        page.headers.push(Header::text("Link",format!(r#"<https://example.invalid/prev>; rel="previous"; results="true", <https://example.invalid/next>; rel="next"; results="{more}"; cursor="PRIVATE_cursor""#)).unwrap());
        let output = success(run(&["issues"], vec![(LIST, page)]));
        assert!(output.starts_with("24h | production | errors | 1 shown\n"));
        assert_eq!(
            output.contains("More available. Run sentry issues --since 24h --limit 25"),
            more
        );
    }
    let missing = success(run(
        &["issue", "123"],
        vec![(ISSUE, response(issue())), (LATEST, failure(404))],
    ));
    assert!(missing.contains("No event found in production. Check the issue link."));
    assert!(missing.contains(LINK));
    assert!(!missing.contains("Release"));
}

#[test]
fn failures_are_actionable_and_never_retried_or_rendered_as_empty_results() {
    let mut limited = failure(429);
    limited
        .headers
        .push(Header::text("Retry-After", "37").unwrap());
    let mut reset = failure(429);
    reset
        .headers
        .push(Header::text("X-Sentry-Rate-Limit-Reset", "1800000000").unwrap());
    for (reply, exit, expected) in [
        (
            failure(401),
            1,
            "Sentry rejected the login (401). Check the broker credential.",
        ),
        (
            failure(403),
            1,
            "Sentry denied access (403). Check project access and event:read.",
        ),
        (
            failure(404),
            1,
            "Sentry could not find this resource (404). Check the link or use the issue number.",
        ),
        (
            limited,
            75,
            "Sentry rate limit reached (429). Wait 37 seconds before trying again.",
        ),
        (
            reset,
            75,
            "Sentry rate limit reached (429). Wait until 2027-01-15 08:00:00 UTC before trying again.",
        ),
        (
            failure(503),
            1,
            "Sentry returned a server error (503). Try again later.",
        ),
        (
            failure(408),
            124,
            "The Sentry request timed out. Try again later.",
        ),
        (
            failure(200),
            1,
            "Sentry returned invalid JSON. Check the API host.",
        ),
        (
            response(json!({"error":"PRIVATE_failure"})),
            1,
            "Sentry returned unexpected issue or event data. Check the API host.",
        ),
        (
            failure(400),
            1,
            "Sentry returned HTTP 400. Check the request and API host.",
        ),
    ] {
        let list_message = if reply.status == 404 {
            "Sentry could not find the configured organization, project or environment (404). Ask the operator to check the settings."
        } else {
            expected
        };
        for (result, message) in [
            (run(&["issues"], vec![(LIST, reply.clone())]), list_message),
            (
                run(
                    &["issue", "APP-42"],
                    vec![("APP-42/?environment=production", reply.clone())],
                ),
                expected,
            ),
            (
                run(
                    &["issue", &format!("{LINK}events/f0/")],
                    vec![(ISSUE, response(issue())), ("123/events/f0/", reply)],
                ),
                expected,
            ),
        ] {
            assert_eq!(result.status, exit);
            assert!(result.stdout.is_empty());
            assert_eq!(result.stderr, format!("{message}\n"));
        }
    }
}

#[test]
fn invalid_options_and_settings_cannot_reach_http() {
    for (key, value) in [
        ("--since", "0h"),
        ("--since", "15d"),
        ("--since", "337h"),
        ("--since", "1w"),
        ("--since", "24h&project=8"),
        ("--limit", "0"),
        ("--limit", "26"),
    ] {
        let CommandRunOutcome::Failed { error } = propose(&["issues", key, value]) else {
            panic!("accepted {value}")
        };
        assert!(error.message.contains(key));
    }
    let max = "?project=7&environment=production&statsPeriod=336h&sort=user&limit=25&query=is%3Aunresolved%20issue.category%3Aerror";
    success(run(
        &["issues", "--since", "336h", "--limit", "25"],
        vec![(max, response(json!([])))],
    ));
    for input in [
        json!({"limit":26,"since":"1h","new":false}),
        json!({"limit":1,"since":"24h&project=8","new":false}),
        json!({"limit":1,"since":"1h","new":false,"extra":true}),
    ] {
        let result = Harness::<Sentry>::get(component())
            .settings(settings())
            .call("sentry.issues.list", input)
            .unwrap();
        assert_ne!(result.status, 0);
        assert!(result.http_calls.is_empty());
    }
    let result = Harness::<Sentry>::get(component())
        .settings(json!({"apiHost":"bad@host","organization":"../","projectId":-1,"extra":"PRIVATE_extra"}))
        .call("sentry.issue.read",json!({"issue":"123"})).unwrap();
    assert_eq!(result.status, 1);
    assert!(result.http_calls.is_empty());
    assert!(!result.stderr.contains("PRIVATE"));
    for key in [
        "apiHost",
        "organization",
        "projectId",
        "environment",
        "extra",
    ] {
        assert!(result.stderr.contains(key), "{}", result.stderr);
    }
}

#[test]
fn broker_reads_the_embedded_triage_skill() {
    let manifest = provider::manifest::<Sentry>().unwrap();
    let files =
        dekopon_broker_host::skills::read(&manifest.id, &std::fs::read(component()).unwrap())
            .unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].skill.to_string(), "sentry");
    assert_eq!(files[0].path, "sentry/SKILL.md");
    assert_eq!(files[0].bytes, include_bytes!("../skills/sentry/SKILL.md"));
}

enum Reply {
    Timeout,
    Body(Vec<u8>),
}

#[derive(Default)]
struct Streams {
    stdout: Vec<u8>,
    stderr: String,
}

// The SDK fixture caps bodies at 64 KiB and cannot inject a transport failure.
fn invoke_with_replies(
    args: &[&str],
    replies: Vec<(&'static str, Reply)>,
    expected: Result<(), u8>,
) -> wasmtime::Result<Streams> {
    use std::sync::OnceLock;
    use wasmtime::{
        Engine, Store,
        component::{Component, Linker, Resource, ResourceType, Val},
    };
    static WASM: OnceLock<Component> = OnceLock::new();
    let wasm = WASM.get_or_init(|| Component::from_file(&Engine::default(), component()).unwrap());
    let engine = wasm.engine();
    let mut store = Store::new(engine, (replies.into_iter(), Streams::default()));
    let mut linker = Linker::<(std::vec::IntoIter<(&str, Reply)>, Streams)>::new(engine);
    let mut streams = linker.instance("dekopon:stdio/streams@0.1.0")?;
    streams.resource("writer", ResourceType::host::<()>(), |_, _| Ok(()))?;
    streams.func_wrap("stdout", |_, ()| Ok((Resource::<()>::new_own(0),)))?;
    streams.func_new("[method]writer.write", |mut store, _, args, results| {
        let [Val::Resource(writer), Val::List(bytes)] = args else {
            panic!("expected stdout bytes")
        };
        writer.resource_drop(&mut store)?;
        for byte in bytes {
            let Val::U8(b) = byte else {
                panic!("expected byte")
            };
            store.data_mut().1.stdout.push(*b);
        }
        results[0] = Val::Result(Ok(None));
        Ok(())
    })?;
    streams.func_wrap("write-stderr", |mut store, (text,): (String,)| {
        store.data_mut().1.stderr.push_str(&text);
        Ok(())
    })?;
    linker
        .instance("dekopon:settings/config@0.1.0")?
        .func_wrap("get", |_, ()| Ok((Some(settings().to_string()),)))?;
    linker.instance("dekopon:http/client@1.1.0")?.func_new(
        "send",
        |mut store, _, args, results| {
            let (path, reply) = store.data_mut().0.next().expect("unexpected request");
            let [Val::Record(request)] = args else {
                panic!("expected request")
            };
            assert_eq!(
                request,
                &[
                    ("method".into(), Val::String("GET".into())),
                    (
                        "uri".into(),
                        Val::String(format!("https://{HOST}{ROOT}{path}"))
                    ),
                    ("headers".into(), Val::List(vec![])),
                    ("body".into(), Val::List(vec![]))
                ]
            );
            results[0] = Val::Result(match reply {
                Reply::Timeout => Err(Some(Box::new(Val::Record(vec![
                    ("code".into(), Val::Enum("timeout".into())),
                    ("message".into(), Val::String("PRIVATE_transport".into())),
                ])))),
                Reply::Body(bytes) => Ok(Some(Box::new(Val::Record(vec![
                    ("status".into(), Val::U16(200)),
                    ("headers".into(), Val::List(vec![])),
                    (
                        "body".into(),
                        Val::List(bytes.into_iter().map(Val::U8).collect()),
                    ),
                ])))),
            });
            Ok(())
        },
    )?;
    let instance = linker.instantiate(&mut store, wasm)?;
    let invoke =
        instance.get_typed_func::<(String, String), (Result<(), u8>,)>(&mut store, "invoke")?;
    let CommandRunOutcome::Proposed {
        capability, input, ..
    } = propose(args)
    else {
        panic!("expected proposal")
    };
    let (status,) = invoke.call(&mut store, (capability.to_string(), input.to_string()))?;
    let (remaining, streams) = store.into_data();
    assert_eq!(remaining.len(), 0);
    assert_eq!(status, expected, "{}", streams.stderr);
    assert!(!streams.stderr.contains("PRIVATE"));
    assert!(!String::from_utf8_lossy(&streams.stdout).contains("PRIVATE"));
    Ok(streams)
}

#[test]
fn component_handles_transport_timeout_without_repeating_the_host_message() -> wasmtime::Result<()>
{
    let output = invoke_with_replies(&["issues"], vec![(LIST, Reply::Timeout)], Err(124))?;
    assert!(output.stdout.is_empty());
    assert_eq!(
        output.stderr,
        "The Sentry request timed out. Try again later.\n"
    );
    Ok(())
}

#[test]
fn large_nested_event_keeps_project_frames_and_omits_context() -> wasmtime::Result<()> {
    let frames: Vec<_> = (1..=58)
        .map(|line| {
            let mut own = frame();
            own["lineNo"] = json!(line);
            own["context"] = json!(vec![(line, "PRIVATE_source".repeat(8)); 7]);
            own
        })
        .collect();
    let mut data = event(json!(frames));
    let exceptions = data["entries"][0]["data"]["values"].as_array_mut().unwrap();
    exceptions.push(exceptions[0].clone());
    let body = response(data).body;
    assert!(body.len() > 100 * 1024);
    let output = invoke_with_replies(
        &["issue", "123"],
        vec![
            (ISSUE, Reply::Body(response(issue()).body)),
            (LATEST, Reply::Body(body)),
        ],
        Ok(()),
    )?;
    assert!(output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("NoMethodError at Shop::Cart#total"));
    assert!(text.contains("app/models/cart.rb:58 total"));
    assert_eq!(text.matches(" total\n").count(), 15);
    assert!(text.ends_with(&format!("101 older frames not shown.\n{HIDDEN}\n")));
    assert!(text.len() < 1500);
    Ok(())
}

#[test]
fn response_limit_applies_to_lists_issues_and_events() -> wasmtime::Result<()> {
    let mut item = issue();
    item["title"] = json!("PRIVATE_title".repeat(8000));
    let mut list_body = response(json!([item])).body;
    list_body.resize(3 * 1024 * 1024, b' ');
    let listed = invoke_with_replies(&["issues"], vec![(LIST, Reply::Body(list_body))], Ok(()))?;
    assert!(String::from_utf8(listed.stdout).unwrap().contains(LINK));
    assert!(listed.stderr.is_empty());

    let too_large = || Reply::Body(vec![b' '; (4096 - 64) * 1024 + 1]);
    for output in [
        invoke_with_replies(&["issues"], vec![(LIST, too_large())], Err(1))?,
        invoke_with_replies(&["issue", "123"], vec![(ISSUE, too_large())], Err(1))?,
        invoke_with_replies(
            &["issue", "123"],
            vec![
                (ISSUE, Reply::Body(response(item).body)),
                (LATEST, too_large()),
            ],
            Err(1),
        )?,
    ] {
        assert!(output.stdout.is_empty());
        assert_eq!(
            output.stderr,
            "The Sentry response was too large. Use a smaller --limit for lists or check Sentry directly.\n"
        );
    }
    Ok(())
}

#[test]
fn release_sources_hide_addresses_and_keep_commits_and_versions() {
    for (value, safe) in [
        ("192.0.2.17", false),
        ("app@192.0.2.17", false),
        ("192.0.2.17@1.2.3", false),
        ("2001:db8::1", false),
        ("PRIVATE@1.2.3-example.invalid", false),
        ("PRIVATE@1.2.3-rc.example.invalid", false),
        ("PRIVATE@1.2.3.example.invalid", false),
        ("PRIVATE@example.invalid", false),
        ("a1b2c3d", true),
        ("0123456789abcdef0123456789abcdef01234567", true),
        ("app@a1b2c3d", true),
        ("v1.2.3", true),
        ("app@1.2.3+7", true),
        ("1.2.3-rc.1", true),
    ] {
        for release in [json!(value), json!({"version":value}), Value::Null] {
            let mut data = event(json!([frame()]));
            if release.is_null() {
                data["tags"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"key":"release","value":value}));
            }
            data["release"] = release;
            let output = detail(issue(), data);
            assert_eq!(output.contains(value), safe, "{value}");
            let shown = if safe { value } else { "not shown" };
            assert!(output.contains(&format!("Release {shown}\n")));
        }
    }
}

#[test]
fn missing_locations_and_unsafe_labels_do_not_mask_safe_details() {
    let mut item = issue();
    item.as_object_mut().unwrap().remove("culprit");
    item["metadata"]["filename"] = Value::Null;
    item["metadata"]["type"] = json!("RecordNotFound");
    item["shortId"] = json!("PRIVATE_id@example.invalid");
    item["status"] = json!("PRIVATE_status");
    item["firstSeen"] = json!("2026-03-01\n04:05:06Z");
    item["lastSeen"] = json!("PRIVATE_last_seen");
    item["lifetime"]["firstSeen"] = json!("PRIVATE_lifetime");
    item["count"] = json!(1);
    item["userCount"] = json!(1);
    let mut data = event(json!([{"function":"total","lineNo":42,"inApp":true}]));
    data["release"] = json!("PRIVATE_release@example.invalid");
    let opened = detail(item.clone(), data);
    for output in [list(json!([item])), opened.clone()] {
        let safe = "ID not given RecordNotFound at file not shown | 1 event, 1 person";
        assert!(output.contains(safe));
        assert!(output.contains("? last ?"));
        assert!(output.contains(LINK));
    }
    assert!(opened.contains("Release not shown\nfile not shown:42 total"));
    let mut data = event(json!([]));
    data["entries"] = json!([{"type":"stacktrace","data":{"frames":[frame()]}}]);
    data["release"] = Value::Null;
    assert!(detail(issue(), data.clone()).contains("Release not given"));
    data["release"] = json!("app@1.2.3+7");
    assert!(detail(issue(), data).contains("Release app@1.2.3+7\napp/models/cart.rb:42 total"));
}

#[test]
fn readme_bearer_covers_the_issue_requests_and_refuses_another_host() {
    let yaml = |file: &str| -> Value {
        let source = include_str!("../README.md")
            .split_once(&format!("```yaml\n# {file}\n"))
            .unwrap()
            .1
            .split_once("\n```")
            .unwrap()
            .0;
        dekopon_core::yaml::from_slice(source.as_bytes()).unwrap()
    };
    let broker = yaml("broker.yaml");
    let map = yaml("secret-map.yaml");
    let entry = &map["secrets"][0];
    assert_eq!(broker["providerSettings"]["sentry"], settings());
    assert_eq!(
        broker["agents"]["assistant"]["credentials"]["sentry"]["default"],
        json!([entry["drn"]])
    );
    assert_eq!(entry["destinations"], json!([HOST]));
    let sentry = &broker["capabilities"]["sentry"];
    for (capability, paths, budget) in [
        ("sentry.issues.list", &[LIST][..], 1),
        (
            "sentry.issue.read",
            &[ISSUE, LATEST, "123/events/deadbeef/"][..],
            2,
        ),
    ] {
        let mut http = sentry["constraints"]["http"].clone();
        http["maxRequests"] =
            sentry["capabilities"][capability]["constraints"]["http"]["maxRequests"].clone();
        assert_eq!(http["maxRequests"], budget);
        assert_eq!(http["allowedHosts"], json!([HOST]));
        assert_eq!(http["allowedMethods"], json!(["GET"]));
        let mut secret = entry["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["capabilities"] == json!([capability]))
            .unwrap()
            .clone();
        assert_eq!(secret["sink"], "httpBearer");
        assert_eq!(secret["maxInjections"], budget);
        assert_eq!(secret["allowedMethods"], http["allowedMethods"]);
        let fields = secret.as_object_mut().unwrap();
        fields.remove("capabilities");
        secret["bindingId"] = fields.remove("id").unwrap();
        secret["secret"] = entry["drn"].clone();
        // Let the HTTP grant through so only the bearer binding can reject this host.
        http["allowedHosts"] = json!([HOST, "other.example.invalid"]);
        let rules = RequestRules {
            grant: &serde_json::from_value(http).unwrap(),
            secret: Some(&serde_json::from_value(secret).unwrap()),
            logins: &[],
            assertion: None,
            slots: &Default::default(),
            ceilings: &HttpHostCeilings::default(),
            authorizer: None,
        };
        let check = |uri| {
            rules.check(HttpRequest {
                method: "GET".into(),
                uri,
                headers: vec![],
                body: vec![],
            })
        };
        for path in paths {
            check(format!("https://{HOST}{ROOT}{path}")).unwrap();
        }
        for uri in [
            format!("https://other.example.invalid{ROOT}{}", paths[0]),
            format!(
                "https://{HOST}/api/0/organizations/other/issues/{}",
                paths[0]
            ),
        ] {
            assert_eq!(
                check(uri).unwrap_err().code,
                dekopon_core::HttpErrorCode::Denied
            );
        }
    }
}

#[test]
fn environment_is_one_query_value_and_calls_need_an_http_grant() {
    let mut config = settings();
    config["environment"] = json!("prod&x=1");
    let input = json!({"limit":10,"new":false,"since":"24h"});
    let path = format!("{ROOT}{}", LIST.replace("production", "prod%26x%3D1"));
    let result = Harness::<Sentry>::get(component())
        .settings(config)
        .http_sequence(
            HOST,
            [(Request::new("GET", path).unwrap(), response(json!([])))],
        )
        .call("sentry.issues.list", input.clone())
        .unwrap();
    assert!(success(result).contains("prod&x=1"));
    for (capability, data) in [
        ("sentry.issues.list", input),
        ("sentry.issue.read", json!({"issue":"123"})),
    ] {
        let error = Harness::<Sentry>::get(component())
            .settings(settings())
            .call(capability, data)
            .unwrap_err();
        assert!(
            matches!(&error, dekopon_provider_sdk_testkit::HarnessError::Invocation(failure)
            if matches!(*failure.error, dekopon_broker_host::BrokerHostError::HostCallRejected {
                reason: dekopon_broker_host::HostCallRejection::Http(_), ..
            })),
            "{error:?}"
        );
    }
}
