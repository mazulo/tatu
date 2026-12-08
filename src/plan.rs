//! Plan resolution: validate, filter by group, order by dependencies.

use crate::exec;
use crate::manifest::{Manifest, ManifestError, Step};
use crate::provider::Provider;
use crate::providers::brew::{BrewPkg, BrewTap, Cask};
use crate::providers::claude::{ClaudeMarketplace, ClaudePlugin};
use crate::providers::cmd::Cmd;
use crate::providers::file::FileProvider;
use crate::providers::gitrepo::GitRepo;
use crate::providers::jsonmerge::JsonMerge;
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug)]
pub struct Planned {
    pub step: Step,
    pub provider: Box<dyn Provider>,
}

/// Resolve the selected, dependency-ordered steps from the manifest.
/// `only` keeps only the listed groups; `skip` removes them. `base` is the
/// manifest's directory, used to resolve relative `source` paths.
pub fn resolve(
    m: &Manifest,
    base: &Path,
    only: Option<&[String]>,
    skip: Option<&[String]>,
) -> Result<Vec<Planned>, ManifestError> {
    m.validate()?;
    let selected: Vec<&Step> = m
        .steps
        .iter()
        .filter(|s| only.is_none_or(|g| g.iter().any(|x| x == &s.group)))
        .filter(|s| skip.is_none_or(|g| !g.iter().any(|x| x == &s.group)))
        .collect();
    let ordered = topo_sort(&selected)?;
    Ok(ordered
        .into_iter()
        .map(|s| Planned {
            step: s.clone(),
            provider: build(&s.provider, base, &s.id),
        })
        .collect())
}

fn build(p: &crate::manifest::Provider, base: &Path, step_id: &str) -> Box<dyn Provider> {
    use crate::manifest::Provider as P;
    match p {
        P::BrewTap { name } => Box::new(BrewTap { name: name.clone() }),
        P::BrewPkg { name, upgrade } => Box::new(BrewPkg {
            name: name.clone(),
            upgrade: *upgrade,
        }),
        P::Cask { name } => Box::new(Cask { name: name.clone() }),
        P::Cmd { run, check, files } => Box::new(Cmd {
            run: run.clone(),
            check: check.clone(),
            files: files.clone(),
        }),
        P::ClaudeMarketplace { repo, name } => {
            Box::new(ClaudeMarketplace::new(repo.clone(), name.clone()))
        }
        P::ClaudePlugin {
            plugin,
            marketplace,
            enable,
        } => Box::new(ClaudePlugin::new(
            plugin.clone(),
            marketplace.clone(),
            *enable,
        )),
        P::JsonMerge { target, source } => {
            Box::new(JsonMerge::new(target.clone(), base.join(source)))
        }
        P::File {
            source,
            target,
            mode,
            force,
        } => Box::new(FileProvider::new(
            base.join(source),
            target.clone(),
            *mode,
            *force,
            step_id.to_string(),
        )),
        P::GitRepo { url, path } => Box::new(GitRepo::new(url.clone(), path.clone())),
        P::Dir { source, target } => Box::new(crate::providers::dir::DirProvider::new(
            base.join(source),
            target.clone(),
        )),
        P::Cron { entries } => Box::new(crate::providers::cron::CronProvider {
            entries: entries.clone(),
            crontab_bin: exec::resolve("crontab"),
        }),
        P::Launchd { label, source } => Box::new(crate::providers::launchd::LaunchdProvider::new(
            label.clone(),
            base.join(source),
        )),
    }
}

/// Stable topological sort: repeatedly take the first ready step in
/// declaration order, so output order is deterministic. Dependencies on steps
/// outside the current selection are ignored (validated to exist in
/// `Manifest::validate`).
fn topo_sort<'a>(steps: &'a [&'a Step]) -> Result<Vec<&'a Step>, ManifestError> {
    let mut remaining: Vec<&Step> = steps.to_vec();
    let mut done: Vec<&Step> = Vec::new();
    let selected_ids: HashSet<&str> = steps.iter().map(|s| s.id.as_str()).collect();
    while !remaining.is_empty() {
        let mut idx = None;
        for (i, s) in remaining.iter().enumerate() {
            let ready = s
                .after
                .iter()
                .all(|d| done.iter().any(|x| x.id == *d) || !selected_ids.contains(d.as_str()));
            if ready {
                idx = Some(i);
                break;
            }
        }
        match idx {
            Some(i) => done.push(remaining.remove(i)),
            None => return Err(ManifestError::Cycle(remaining[0].id.clone())),
        }
    }
    Ok(done)
}
