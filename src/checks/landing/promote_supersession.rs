use super::*;
use crate::checks::landing::promote::reconcile;

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Release {
    original_failure: ActiveFailure,
    candidate: String,
    main: String,
    reason: String,
    pub(super) verification: VerifiedCandidate,
    promotion: Option<serde_json::Value>,
}

impl ActiveFailure {
    pub(super) fn key(&self) -> String {
        format!("{}:{}", self.candidate, self.job_key)
    }
}

impl RepairState {
    pub(super) fn failures(&self) -> Vec<ActiveFailure> {
        self.active
            .iter()
            .chain(self.other.values())
            .cloned()
            .collect()
    }

    pub(super) fn update(&mut self, active: ActiveFailure) {
        let key = active.key();
        if let Some(other) = self.other.get_mut(&key) {
            *other = active;
        } else {
            self.active = Some(active);
        }
    }

    fn retire(&mut self, key: &str) {
        if self.active.as_ref().is_some_and(|a| a.key() == key) {
            self.active = self.other.pop_first().map(|(_, value)| value);
        } else {
            self.other.remove(key);
        }
    }
}

pub(in crate::checks::landing::promote) fn lock(
    state: &Path,
    hub: Github<'_>,
) -> Result<fs::File, crate::Error> {
    let dir = dir(state);
    local::private_directory(&dir)?;
    let file = local::private_file(
        &dir.join(format!("lock-{}", state_file_name(hub.repo, hub.onto))),
        true,
    )?;
    file.try_lock().map_err(|_| {
        crate::checks::landing::promote::admission::Held(
            "another promotion decision is in progress; retry when it finishes".into(),
        )
    })?;
    Ok(file)
}

pub(in crate::checks::landing::promote) fn reconcile_repairs(
    ctx: &Context<'_>,
    tip: &str,
    merged: &[Merged],
    synchronised: bool,
) -> Result<Vec<String>, crate::Error> {
    let mut state = load_state(ctx.state_dir, ctx.hub.repo, ctx.hub.onto)?;
    let mut holds = Vec::new();
    for failure in state.failures() {
        if !synchronised && merged.is_empty() {
            break;
        }
        let result = receipt(ctx, &failure, tip, merged, synchronised);
        match result {
            Ok(Some(release)) => {
                let key = failure.key();
                state.retire(&key);
                state.released.insert(key, release);
                save_state(ctx.state_dir, ctx.hub.repo, ctx.hub.onto, &mut state)?;
            }
            Ok(None) | Err(_) if !synchronised || failure.kind != FailureKind::Reproducible => {}
            Ok(None) => holds.push(format!(
                "Waiting for a verified promotion delivering a replacement for {} on {}",
                failure.job_name, failure.candidate
            )),
            Err(e) => holds.push(format!(
                "Waiting for {} on {tip} to supersede {}: {e}",
                failure.job_name, failure.candidate
            )),
        }
    }
    Ok(holds)
}

fn receipt(
    ctx: &Context<'_>,
    active: &ActiveFailure,
    tip: &str,
    merged: &[Merged],
    synchronised: bool,
) -> Result<Option<Release>, crate::Error> {
    let promotion = reconcile::green_merge(
        ctx,
        tip,
        Some(&active.candidate),
        merged,
        Some(&active.job_name),
    )?;
    let candidate = match promotion {
        Some(pr) if !synchronised => pr.head_ref_oid.as_str(),
        Some(_) => tip,
        None if synchronised
            && tip != active.candidate
            && integrate::is_ancestor(
                ctx.root,
                &active.candidate,
                tip,
                crate::checks::landing::promote::deadline::fresh_budget(),
            )?
            && integrate::is_ancestor(
                ctx.root,
                tip,
                ctx.main,
                crate::checks::landing::promote::deadline::fresh_budget(),
            )? =>
        {
            tip
        }
        None => return Ok(None),
    };
    let platform = active
        .platform
        .as_deref()
        .ok_or("missing original runner platform")?;
    let verification = match hosted_verification(ctx, active, candidate, platform) {
        Err(error)
            if let Some(pr) = promotion
                && pr.head_ref_oid != candidate =>
        {
            hosted_verification(ctx, active, &pr.head_ref_oid, platform)
                .map_err(|other| format!("{error}; delivered head {}: {other}", pr.head_ref_oid))?
        }
        result => result?,
    };
    if !reconcile::current(ctx, tip)? {
        return Err("branch heads changed during repair verification".into());
    }
    let reason = if synchronised {
        "verified replacement delivered; nothing waits to be promoted"
    } else {
        "a green promotion delivered the verified replacement"
    };
    let promotion = promotion.map(|pr| {
        serde_json::json!({
            "number": pr.number,
            "head": pr.head_ref_oid,
            "merged_at": pr.merged_at,
            "merge_commit": pr.merge_commit.as_ref().map(|c| &c.oid),
            "check": active.job_name,
            "conclusion": "success"
        })
    });
    Ok(Some(Release {
        original_failure: active.clone(),
        candidate: verification.candidate.clone(),
        main: ctx.main.to_owned(),
        reason: reason.into(),
        verification,
        promotion,
    }))
}
