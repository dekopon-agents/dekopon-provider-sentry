mod api;
mod render;

use api::{Config, Error, IssueRef};
use dekopon_provider_sdk::provider::{
    Capability, Http, Proposal, Provider, Settings, Stdout, Usage,
};
use dekopon_provider_sdk::{EffectKind, RiskLevel};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

dekopon_provider_sdk::skills!("sentry/SKILL.md");

pub struct Sentry;

#[derive(clap::Parser)]
#[command(
    name = "sentry",
    about = "Read Sentry errors for one project and environment.",
    after_help = "Start with sentry issues --since 24h, then sentry issue APP-42.",
    disable_help_subcommand = true
)]
pub enum Args {
    /// Rank unresolved errors by people affected (one GET).
    ///
    /// Among fetched errors, ties show most events first. The header shows how
    /// many are listed and the total when known. A capped total says "at least".
    /// "first in window" is the first event in this period. "lifetime first"
    /// is the issue's first event when available. List times show whole seconds
    /// and keep the original time zone.
    ///
    /// If more are available, keep your filters and raise the limit, as in
    /// sentry issues --since 24h --limit 25. At 25, a shorter window narrows
    /// the search. At --since 1h and 25, both limits are reached.
    Issues(List),
    /// Show one error and its newest project frames (up to two GETs).
    Issue(Read),
}

#[derive(clap::Args, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct List {
    /// Hours or days, up to 14d.
    #[arg(long, default_value = "24h")]
    since: String,
    /// Only errors first seen in that window.
    #[arg(long)]
    new: bool,
    /// Show 1 to 25 errors.
    #[arg(long, default_value_t = 10)]
    limit: u8,
}

#[derive(clap::Args, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Read {
    /// Use a result from sentry issues or a link to a specific event.
    #[arg(value_name = "LINK|SHORT-ID|NUMBER")]
    issue: String,
}

impl List {
    const MAX_LIMIT: u8 = 25;

    fn validate(&self) -> Result<(), Error> {
        let span = self
            .since
            .strip_suffix('h')
            .map(|s| (s, 336))
            .or_else(|| self.since.strip_suffix('d').map(|s| (s, 14)));
        if !span.is_some_and(|(n, max)| {
            !n.starts_with('0')
                && n.bytes().all(|b| b.is_ascii_digit())
                && n.parse::<u16>().is_ok_and(|value| value <= max)
        }) {
            return Err(Error::Window);
        }
        if !(1..=Self::MAX_LIMIT).contains(&self.limit) {
            return Err(Error::Limit);
        }
        Ok(())
    }
}

impl Provider for Sentry {
    const ID: &'static str = "sentry";
    const COMMAND_WORDS: &'static [&'static str] = &["sentry"];
    const DESCRIPTION: &'static str =
        "Rank unresolved Sentry errors and inspect one project's stack frames.";
    type Args = Args;
    type Capabilities = (List, Read);

    fn propose(args: Args, _: bool) -> Result<Proposal<Self>, Usage> {
        Ok(match args {
            Args::Issues(list) => {
                list.validate()
                    .map_err(|error| Usage::new(error.to_string()))?;
                Proposal::to::<List>(list)
            }
            Args::Issue(read) => Proposal::to::<Read>(read),
        })
    }
}

type Needs = (Settings<Value>, Http);

impl Capability for List {
    type Provider = Sentry;
    const NAME: &'static str = "issues.list";
    const DESCRIPTION: &'static str =
        "List unresolved errors by people affected in the selected window.";
    const EFFECT: EffectKind = EffectKind::ReadOnly;
    const RISK: RiskLevel = RiskLevel::Low;
    type Input = Self;
    type Needs = Needs;
    type Error = Error;

    fn run(list: Self, (settings, http): Needs, out: &mut Stdout) -> Result<(), Error> {
        list.validate()?;
        let settings = settings.into_inner();
        let config = Config::parse(&settings)?;
        let (issues, coverage) = config.list(&http, &list)?;
        render::list(out, &config, &list, issues, coverage)
    }
}

impl Capability for Read {
    type Provider = Sentry;
    const NAME: &'static str = "issue.read";
    const DESCRIPTION: &'static str = "Inspect a Sentry issue and its latest or linked event.";
    const EFFECT: EffectKind = EffectKind::ReadOnly;
    const RISK: RiskLevel = RiskLevel::Low;
    type Input = Self;
    type Needs = Needs;
    type Error = Error;

    fn run(read: Self, (settings, http): Needs, out: &mut Stdout) -> Result<(), Error> {
        let settings = settings.into_inner();
        let config = Config::parse(&settings)?;
        let target = IssueRef::parse(&config, &read.issue)?;
        let issue = config.issue(&http, &target)?;
        let event = config.event(&http, &target, &issue)?;
        render::detail(out, &config, &issue, event)
    }
}

mod export {
    dekopon_provider_sdk::export!(super::Sentry);
}
