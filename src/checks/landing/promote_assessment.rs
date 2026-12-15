use super::*;
use repair::Context;

pub(super) fn assess(
    state_dir: &Path,
    root: &Path,
    hub: postsubmit::Github<'_>,
    config: &gate::Config,
    merge: bool,
    dry_run: bool,
    recovered_merge: Option<Merged>,
) -> Result<Promotion, crate::Error> {
    let remote = &config.remote;
    let guard = admission::Admission {
        state: state_dir,
        root,
        remote,
        hub,
    };
    let guard = (!dry_run && guard.enabled()?).then_some(guard);
    let mut admission_hold = if let Some(a) = &guard {
        a.disarm()?;
        a.guard(None, None, false).err().map(|e| e.to_string())
    } else {
        None
    };
    let merged_back = if !dry_run && admission_hold.is_none() {
        merge_back(
            state_dir,
            root,
            remote,
            hub.onto,
            hub.into,
            hub,
            guard.as_ref(),
        )
    } else {
        None
    };
    let deadline = deadline::fresh_budget();
    let tip = integrate::remote_tip(root, remote, hub.onto, deadline)?;
    let main = integrate::remote_tip(root, remote, hub.into, deadline)?;
    let ctx = Context {
        state_dir,
        root,
        hub,
        main: &main,
        promoted: &[],
        config,
    };
    let equal = crate::checks::landing::checkout::policy_tree(root, &tip)?
        == crate::checks::landing::checkout::policy_tree(root, &main)?;
    let mut history_hold = None;
    let mut merged: Vec<Merged> = match list_pulls(
        hub.gh,
        hub.repo,
        hub.into,
        "merged",
        None,
        MERGED_FIELDS,
        deadline,
    ) {
        Ok(rows) => rows,
        Err(error) if equal && !dry_run => {
            history_hold = Some(format!(
                "waiting for readable merged promotion receipts: {error}"
            ));
            Vec::new()
        }
        Err(error) => return Err(error),
    };
    if let Some(receipt) = recovered_merge
        && !merged.iter().any(|pr| pr.number == receipt.number)
        && let Some(commit) = &receipt.merge_commit
        && integrate::is_ancestor(root, &commit.oid, &main, deadline)?
    {
        merged.push(receipt);
    }
    let (promoted, _) = promoted(root, &tip, hub.onto, merged.clone(), deadline);
    let (mut delivery, _) = listing(&ctx, &tip, &promoted, merged_back)?;
    if equal {
        delivery.changes = 0;
        delivery.fixes.clear();
        delivery.batch = Batch::new(0, None, config.max_batch, crate::shell::now_ms());
        delivery.delivery = "synchronised";
    }
    let synchronised = delivery.changes == 0;
    if let Some(a) = &guard
        && admission_hold.is_none()
    {
        admission_hold = a
            .guard(Some(&tip), Some(&main), false)
            .err()
            .map(|e| e.to_string());
    }
    let mut holds = if dry_run || history_hold.is_some() {
        Vec::new()
    } else {
        repair::supersession::reconcile_repairs(&ctx, &tip, &merged, synchronised)?
    };
    let missing_repair = !holds.is_empty() || history_hold.is_some();
    holds.extend(history_hold);
    holds.extend(admission_hold);
    if !holds.is_empty() {
        delivery.admission_hold = Some(holds.join("; "));
    }
    let mut result = if synchronised {
        delivery
    } else {
        match promote_work(&ctx, &delivery, &merged, guard.as_ref(), merge, dry_run) {
            Err(err) if err.is::<admission::Held>() => {
                delivery.result = Promoted::AdmissionHeld;
                delivery.admission_hold = Some(err.to_string());
                delivery
            }
            result => result?,
        }
    };
    if !dry_run
        && !missing_repair
        && result.line.is_none()
        && !matches!(
            result.result,
            Promoted::RepairPending { .. } | Promoted::ChecksFailed { .. }
        )
    {
        let exact_pass = hub.accepted_tip(&tip);
        if exact_pass && reconcile::current(&ctx, &tip)? {
            result.line = Some(record_line(
                state_dir,
                root,
                &tip,
                false,
                deadline::fresh_budget(),
            ));
        } else if result.admission_hold.is_none() {
            result.line = reconcile::merged_verdict(&ctx, &tip, &merged).unwrap_or_else(|e| {
                Some(Line::NotRecorded {
                    error: e.to_string(),
                })
            });
        }
    }
    Ok(result)
}

fn listing(
    ctx: &Context<'_>,
    head: &str,
    promoted: &[String],
    merged_back: Option<MergedBack>,
) -> Result<(Promotion, Vec<(String, String)>), crate::Error> {
    let (total, changes, fixes, oldest) = deadline::step(
        "listing commits to promote",
        deadline::budget(),
        |deadline| landed(ctx.root, head, ctx.main, promoted, deadline),
    )?;
    Ok((
        Promotion {
            onto: ctx.hub.onto.into(),
            into: ctx.hub.into.into(),
            head: head.into(),
            since: promoted.first().cloned(),
            changes: total,
            fixes,
            batch: Batch::new(total, oldest, ctx.config.max_batch, crate::shell::now_ms()),
            result: Promoted::NothingToPromote,
            line: None,
            repair: None,
            merged_back,
            delivery: if total == 0 {
                "synchronised"
            } else {
                "pending"
            },
            admission_hold: None,
            evidence: vec![],
        },
        changes,
    ))
}

fn range_is_breaking(
    root: &Path,
    base: &str,
    head: &str,
    deadline: Instant,
) -> Result<bool, crate::Error> {
    let range = format!("{base}..{head}");
    let log = git::output(
        root,
        &["log", "--no-merges", "-z", "--format=%B", &range, "--"],
        deadline,
        16 << 20,
    )?;
    Ok(String::from_utf8_lossy(&log).split('\0').any(breaking))
}

fn promote_work(
    ctx: &Context<'_>,
    delivery: &Promotion,
    merged: &[Merged],
    admission: Option<&admission::Admission<'_>>,
    merge: bool,
    dry_run: bool,
) -> Result<Promotion, crate::Error> {
    let tip = &delivery.head;
    let held = delivery.admission_hold.is_some();
    let Context {
        root,
        hub,
        config,
        main,
        ..
    } = *ctx;
    let (gh, repository, into, onto, remote) =
        (hub.gh, hub.repo, hub.into, hub.onto, config.remote.as_str());
    let (head, branch, pushed, initial_repair) = match repair::resolve_candidate(
        ctx,
        tip,
        merged,
        admission.filter(|_| !held),
        dry_run,
        held,
    )? {
        repair::Candidate::Promote {
            head,
            branch,
            pushed,
            repair,
        } => (head, branch, pushed, repair),
        repair::Candidate::Suppressed {
            head,
            url,
            failed_head,
            check,
            reason,
            line,
            repair,
        } => {
            let mut holds = delivery.admission_hold.iter().cloned().collect::<Vec<_>>();
            holds.push(reason.clone());
            return Ok(Promotion {
                head,
                result: Promoted::RepairPending {
                    url,
                    failed_head,
                    check,
                    reason,
                },
                admission_hold: Some(holds.join("; ")),
                line,
                repair: Some(repair),
                ..delivery.clone()
            });
        }
    };
    if held {
        return Ok(Promotion {
            result: Promoted::AdmissionHeld,
            ..delivery.clone()
        });
    }
    let (promoted, lost) = promoted(root, &head, onto, merged.to_vec(), deadline::fresh_budget());
    let (mut promotion, changes) = listing(ctx, &head, &promoted, delivery.merged_back.clone())?;
    promotion.repair = initial_repair;
    if promotion.changes == 0 {
        return Ok(promotion);
    }
    if let Some(a) = admission {
        a.guard(Some(&head), Some(main), true)?;
    }
    let rules = if dry_run && !config.commit_override {
        Vec::new()
    } else {
        branch_rules(
            gh,
            repository,
            into,
            Instant::now() + deadline::call_limit(),
        )
    };
    let methods = (config.commit_override && admission.is_none())
        .then(|| {
            deadline::step(
                &format!("reading merge methods for {repository}"),
                deadline::call_limit(),
                |deadline| MergeMethods::read(gh, repository, &rules, deadline),
            )
        })
        .transpose()?;
    let (title, body) = text(
        onto,
        into,
        promotion.since.as_deref(),
        &changes,
        promotion.changes,
        range_is_breaking(root, main, &head, deadline::fresh_budget())?,
        &promotion.fixes,
        &promotion.batch,
        methods.is_some_and(MergeMethods::uses_squash),
        lost,
    );
    if dry_run {
        return Ok(Promotion {
            result: Promoted::DryRun { title, body },
            ..promotion
        });
    }
    let pull = Pull {
        checkpoint: hub.checkpoint,
        gh,
        repository,
        into,
        title: &title,
        body: &body,
        rules,
        methods,
        admission,
        main,
    };
    let repair_ctx = Context {
        promoted: &promoted,
        ..*ctx
    };
    if let Some(checkpoint) = hub.checkpoint {
        checkpoint.candidate(root, &head, None)?;
    }
    open_or_update(
        &pull,
        &repair_ctx,
        remote,
        &branch,
        pushed,
        promotion,
        merge,
    )
}
