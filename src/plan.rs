//! Plan resolution: validate, filter by group, order by dependencies.

use crate::manifest::{Manifest, ManifestError, Step};
use crate::provider::Provider;
use crate::providers::brew::{BrewPkg, BrewTap, Cask};
use crate::providers::cmd::Cmd;
use std::collections::HashSet;

#[derive(Debug)]
pub struct Planned {
    pub step: Step,
    pub provider: Box<dyn Provider>,
}

/// Resolve the selected, dependency-ordered steps from the manifest.
/// `only` keeps only the listed groups; `skip` removes them.
pub fn resolve(
    m: &Manifest,
    only: Option<&[String]>,
    skip: Option<&[String]>,
) -> Result<Vec<Planned>, ManifestError> {
    m.validate()?;
    let selected: Vec<&Step> = m
        .steps
        .iter()
        .filter(|s| only.map_or(true, |g| g.iter().any(|x| x == &s.group)))
        .filter(|s| skip.map_or(true, |g| !g.iter().any(|x| x == &s.group)))
        .collect();
    let ordered = topo_sort(&selected)?;
    Ok(ordered
        .into_iter()
        .map(|s| Planned {
            step: s.clone(),
            provider: build(&s.provider),
        })
        .collect())
}

fn build(p: &crate::manifest::Provider) -> Box<dyn Provider> {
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
