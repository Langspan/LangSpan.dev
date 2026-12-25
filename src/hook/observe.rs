use super::*;

pub(super) const FILES_PER_REQUEST: usize = 64;

pub(super) fn paged_id(kind: &str, source: &str, ids: &Identities, page: usize) -> String {
    wire_id(
        kind,
        &[
            source,
            &ids.session_id,
            &ids.operation_id,
            &page.to_string(),
        ],
    )
}

impl Session<'_> {
    pub(super) fn observe(
        &mut self,
        ids: &Identities,
        operation: &langspan_core::ToolIdentity,
        keys: Vec<String>,
        result: ToolResult,
        files: Vec<langspan_core::ObservedFile>,
    ) -> Reply {
        if let Err(failure) = self.attach(ids) {
            return failure_reply(failure);
        }
        let lease_id =
            super::wait::admission_of(&self.config.state_dir, &ids.operation_id, &ids.admit);
        let observed = self.call(
            post_request_id(self.source, ids, result),
            Command::ObserveTool {
                session_id: ids.session_id.clone(),
                operation: operation.clone(),
                paths: keys,
                result,
                lease_id: Some(lease_id),
                written: Some(files),
            },
        );
        let response = match observed {
            Ok(response) => response,
            Err(failure) => return failure_reply(failure),
        };
        let Outcome::Observed { observation } = &response.outcome else {
            return Reply::none("unknown", "unexpected observation outcome");
        };
        let relation = format!("{:?}", observation.lease_relation).to_lowercase();
        let coverage = match observation.lease_relation {
            langspan_core::LeaseRelation::Expired | langspan_core::LeaseRelation::Invalidated => {
                "late_observation"
            }
            langspan_core::LeaseRelation::NotAdmitted => "observed_unadmitted",
            langspan_core::LeaseRelation::ScopeMismatch
            | langspan_core::LeaseRelation::InputMismatch => "observed_mismatch",
            _ => "observed",
        };
        let ended = match observation.lease_relation {
            langspan_core::LeaseRelation::Current => "completed",
            _ => &relation,
        };
        Reply::none(coverage, format!("observation; admission {ended}"))
    }

    pub(super) fn record_source(
        &self,
        ids: &Identities,
        files: Vec<langspan_core::ObservedFile>,
        origin: langspan_core::SourceOrigin,
    ) -> Result<usize, Failure> {
        let kind = match origin {
            langspan_core::SourceOrigin::Read => "source-read",
            langspan_core::SourceOrigin::Write => "source-write",
            langspan_core::SourceOrigin::Refused => "source-refused",
            langspan_core::SourceOrigin::Snapshot => "source-snapshot",
        };
        for (page, files) in files.chunks(FILES_PER_REQUEST).enumerate() {
            self.call(
                paged_id(kind, self.source, ids, page),
                Command::ObserveSource {
                    session_id: ids.session_id.clone(),
                    files: files.to_vec(),
                    origin,
                },
            )?;
        }
        Ok(files.len())
    }

    pub(super) fn read(&self, ids: &Identities, files: Vec<langspan_core::ObservedFile>) -> Reply {
        if let Err(failure) = self.attach(ids) {
            return failure_reply(failure);
        }
        match self.record_source(ids, files, langspan_core::SourceOrigin::Read) {
            Ok(0) => Reply::none(
                "unsupported",
                "file version could not be read within bounds",
            ),
            Ok(_) => Reply::none("read_recorded", "read version recorded"),
            Err(failure) => failure_reply(failure),
        }
    }
}

pub(super) fn observed_files(root: &Path, keys: &[String]) -> Vec<langspan_core::ObservedFile> {
    located_files(root, keys, &[], Instant::now(), None).0
}
