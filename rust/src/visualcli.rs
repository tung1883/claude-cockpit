//! `tayson map`, `tayson docs` and `tayson rules`: the repository views from the
//! terminal, for the folder it is run in. `check` forms exit with 1 when
//! something needs attention, so they can guard a merge.

use crate::{archdocs, flows, repomap, rules, ui};
use anyhow::{bail, Result};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

fn here() -> Result<PathBuf> {
    repomap::root_of(&std::env::current_dir()?)
}

/// Whether something was found that needs a person.
pub type Attention = bool;

pub fn map(args: &[String]) -> Result<Attention> {
    let map = repomap::scan(&here()?)?;
    match args.first().map(String::as_str) {
        None => {}
        // All of it, for scripts.
        Some("--json") => {
            println!("{}", serde_json::to_string_pretty(&map)?);
            return Ok(false);
        }
        Some(other) => bail!("`tayson map` takes `--json`, not `{other}`"),
    }
    let references: usize = map.modules.iter().map(|m| m.uses.len()).sum();
    println!("{} modules, {references} references between them", map.modules.len());
    for area in &map.areas {
        println!("  {:<32} {:>3} modules", area, map.modules.iter().filter(|m| &m.area == area).count());
    }
    for group in &map.loops {
        println!("\nA loop of {}: {}", group.len(), group.join(", "));
    }
    for skipped in &map.skipped {
        println!("{}", ui::color::red(&format!("left out: {skipped}")));
    }
    Ok(false)
}

pub fn docs(args: &[String]) -> Result<Attention> {
    let write = match args.first().map(String::as_str) {
        None | Some("check") => false,
        Some("write") => true,
        Some(other) => bail!("`tayson docs` takes `check` or `write`, not `{other}`"),
    };
    let root = here()?;
    let pages = archdocs::plan(&root, &repomap::scan(&root)?)?;
    let mut attention = false;
    for page in &pages {
        let status = match page.status {
            archdocs::Status::Current => "up to date",
            archdocs::Status::Outdated => "out of date",
            archdocs::Status::Missing => "not written",
            archdocs::Status::Orphan => "no longer applies",
            archdocs::Status::Broken => "markers damaged",
        };
        println!("{:<48} {status}", page.path);
        if page.status != archdocs::Status::Current {
            attention = true;
            if page.status != archdocs::Status::Missing {
                page.why.iter().for_each(|why| println!("    {why}"));
            }
        }
    }
    // Process pages are written by people: they are only checked. A draft is
    // not out of date, so it does not fail the check.
    let mut stale_flows = false;
    for flow in flows::list(&root)? {
        let status = match flow.status {
            flows::Status::Draft => "draft, not reviewed",
            flows::Status::Reviewed => "reviewed, code unchanged",
            flows::Status::CodeChanged => "needs review: code changed",
            flows::Status::DiagramChanged => "needs review: diagram edited",
            flows::Status::Broken => "broken",
        };
        println!("{:<48} {status}", flow.path);
        if !matches!(flow.status, flows::Status::Draft | flows::Status::Reviewed) {
            stale_flows = true;
            flow.why.iter().for_each(|why| println!("    {why}"));
        }
    }
    attention |= stale_flows;
    if write {
        let written = archdocs::write(&root, &pages)?;
        println!("\nWrote {} page(s).", written.len());
        // Orphans and damaged pages are left for a person.
        attention = stale_flows || pages.iter().any(|p| matches!(p.status, archdocs::Status::Orphan | archdocs::Status::Broken));
    }
    Ok(attention)
}

fn describe(rule: &rules::RuleStatus) -> String {
    let mut out = format!("{} {}\n    {}\n", if rule.attention { "!" } else { " " }, rule.id, rule.text);
    for link in &rule.links {
        let state = match link.state {
            rules::LinkState::Reviewed => "as reviewed",
            rules::LinkState::Changed => "CHANGED since review",
            rules::LinkState::Missing => "MISSING",
            rules::LinkState::Unreviewed => "not reviewed",
            rules::LinkState::Unreadable => "UNREADABLE",
        };
        out.push_str(&format!("    {} · {state}\n", link.name));
    }
    for other in &rule.touched {
        out.push_str(&format!("    branch {} changed {}\n", other.branch, other.links.join(", ")));
    }
    match (&rule.test, &rule.latest) {
        (None, _) => out.push_str("    no test\n"),
        (Some(_), None) => out.push_str("    test never run here\n"),
        (Some(_), Some(run)) => {
            let outcome = match run.outcome {
                rules::Outcome::Passed if run.no_tests => "succeeded, but no test seems to have run",
                rules::Outcome::Passed => "test passed",
                rules::Outcome::Failed => "test FAILED",
                rules::Outcome::Timeout => "test timed out",
                rules::Outcome::Cancelled => "test cancelled",
            };
            let fresh = match rule.freshness {
                Some(rules::Freshness::ThisCode) => "on exactly this code",
                Some(rules::Freshness::SameLinks) => "before other code changed; the linked code is the same",
                Some(rules::Freshness::Stale) => "before the linked code changed",
                Some(rules::Freshness::Unsure) => "while the code was changing",
                Some(rules::Freshness::OtherCommand) | None => "with a different command",
            };
            out.push_str(&format!("    {outcome} {fresh}\n"));
        }
    }
    out
}

pub fn rules(args: &[String]) -> Result<Attention> {
    let root = here()?;
    match args.first().map(String::as_str) {
        None | Some("check") => {
            let report = rules::report(&root)?;
            if report.rules.is_empty() {
                println!("No rules yet. They live in {}; the desktop app's Rules screen writes them.", rules::RULES_FILE);
            }
            report.rules.iter().for_each(|rule| print!("{}", describe(rule)));
            Ok(report.rules.iter().any(|r| r.attention))
        }
        Some("run") => {
            let Some(id) = args.get(1) else { bail!("`tayson rules run <id>`") };
            let report = rules::report(&root)?;
            let Some(rule) = report.rules.iter().find(|r| &r.id == id) else { bail!("there is no rule `{id}`") };
            let Some(command) = &rule.test else { bail!("the rule `{id}` has no test") };
            if !rule.approved {
                // No flag skips this: the command comes with the repository.
                println!("This command comes from the repository and has not run here before:\n\n    {command}\n");
                print!("It runs with your permissions. Type yes to approve it: ");
                std::io::stdout().flush()?;
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                if answer.trim() != "yes" {
                    bail!("not run");
                }
                rules::approve(&root, id, command)?;
            }
            println!("Running: {command}");
            let evidence = rules::run(&root, id, rules::TIMEOUT, &AtomicBool::new(false))?;
            println!("{}\n", evidence.output);
            let after = rules::report(&root)?;
            after.rules.iter().filter(|r| &r.id == id).for_each(|rule| print!("{}", describe(rule)));
            Ok(evidence.outcome != rules::Outcome::Passed || evidence.no_tests || evidence.changed_during)
        }
        Some(other) => bail!("`tayson rules` takes `check` or `run <id>`, not `{other}`"),
    }
}
