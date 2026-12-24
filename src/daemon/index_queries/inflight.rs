//! Matching in-flight symbols from other worktrees against a workspace's index
//! (roadmap C7, issue #952).

use super::{InflightAt, Registration};

/// An in-flight name defined or mentioned in more files than this is too common
/// for a briefing notice (issue #952, matching #945's prompt-target bound).
const INFLIGHT_NAME_FILES: usize = 3;

/// Which of `offered` the asking workspace's files mention: the files in
/// `among` for a briefing, any file for `graph inflight`. Each found
/// item comes with its place in `offered`. `keep` decides which count
/// toward `limit`; the flag says more were found. The coverage is the
/// asking workspace's, and an asking workspace without a complete scan
/// finds nothing.
#[allow(clippy::type_complexity)]
pub(super) fn inflight_mentioned(
    graph: &crate::graph::Index,
    of: &Registration,
    workspace_id: &str,
    among: Option<&std::collections::BTreeSet<String>>,
    offered: Vec<InflightAt>,
    limit: usize,
    keep: impl Fn(&langspan_core::InflightSymbol) -> bool,
) -> Result<
    (
        Vec<(usize, langspan_core::InflightSymbol)>,
        langspan_core::GraphCoverage,
        bool,
    ),
    Box<dyn std::error::Error + Send + Sync>,
> {
    if offered.is_empty() {
        let ((), coverage) = graph.with_coverage(of, |_| Ok(()))?;
        return Ok((Vec::new(), coverage, false));
    }
    let ((found, more), coverage) = graph.with_coverage(of, |graph| {
        let imports = graph.imports_of(workspace_id, among)?;
        let mut found = Vec::new();
        let mut common = std::collections::HashMap::new();
        for (place, (other, (path, name, kind, signature, renamed_from))) in
            offered.into_iter().enumerate()
        {
            let mut mentioned_in = std::collections::BTreeSet::new();
            let mut any_specific = false;
            for candidate in std::iter::once(&name).chain(renamed_from.as_ref()) {
                if among.is_some() {
                    let is_common = match common.get(candidate) {
                        Some(known) => *known,
                        None => {
                            let found = graph.name_in_more_than(
                                workspace_id,
                                candidate,
                                INFLIGHT_NAME_FILES,
                            )?;
                            common.insert(candidate.clone(), found);
                            found
                        }
                    };
                    if is_common {
                        continue;
                    }
                }
                any_specific = true;
                mentioned_in.extend(graph.mentioning(
                    workspace_id,
                    (&path, candidate),
                    &imports,
                    among,
                    langspan_core::INFLIGHT_MENTIONS,
                )?);
            }
            if any_specific && among.is_some_and(|among| among.contains(&path)) {
                mentioned_in.insert(path.clone());
            }
            let mentioned_in: Vec<String> = mentioned_in
                .into_iter()
                .take(langspan_core::INFLIGHT_MENTIONS)
                .collect();
            if mentioned_in.is_empty() {
                continue;
            }
            let item = langspan_core::InflightSymbol {
                workspace_id: other,
                path,
                name,
                kind,
                signature,
                mentioned_in,
                renamed_from,
            };
            if !keep(&item) {
                continue;
            }
            if found.len() == limit {
                return Ok((found, true));
            }
            found.push((place, item));
        }
        Ok((found, false))
    })?;
    if !coverage.scanned {
        return Ok((Vec::new(), coverage, false));
    }
    Ok((found, coverage, more))
}
