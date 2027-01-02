use crate::{
    console_safety::Risk,
    error::AppError,
    impact::{Impact, ImpactCount, SchemaRevision},
    query::QueryMode,
    sql_parameters::ParameterValues,
};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

pub(crate) type RiskSummary = [Risk];
const REVIEW_LIFETIME: Duration = Duration::from_secs(60);

pub(crate) fn needs_review(risk: &RiskSummary, count: ImpactCount, threshold: Option<u64>) -> bool {
    !risk.is_empty() || threshold.is_some_and(|limit| count.warns_at(limit))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReviewScope {
    pub tab_id: String,
    pub sql: String,
    pub parameters: Option<ParameterValues>,
    pub mode: QueryMode,
    pub selection: Option<(u32, u32)>,
    pub policy_revision: u64,
    pub lease_id: Option<Uuid>,
}

pub(crate) struct IssuedReview {
    id: Uuid,
    scope: ReviewScope,
    expires: Instant,
    schema: SchemaRevision,
}

impl IssuedReview {
    pub fn new(
        scope: ReviewScope,
        schema: SchemaRevision,
        lease_deadline: Option<Instant>,
        now: Instant,
    ) -> Result<Self, AppError> {
        let expires = lease_deadline.map_or(now + REVIEW_LIFETIME, |lease| {
            lease.min(now + REVIEW_LIFETIME)
        });
        if expires <= now {
            return Err(stale_review());
        }
        Ok(Self {
            id: Uuid::new_v4(),
            scope,
            expires,
            schema,
        })
    }

    pub fn receipt(&self, now: Instant) -> (String, u64) {
        (
            self.id.to_string(),
            self.expires.saturating_duration_since(now).as_millis() as u64,
        )
    }

    pub fn expired(&self, now: Instant) -> bool {
        self.expires <= now
    }

    /// Access to the owning session is serialized by the session registry.
    pub fn consume(
        slot: &mut Option<Self>,
        id: &str,
        scope: &ReviewScope,
        now: Instant,
    ) -> Result<SchemaRevision, AppError> {
        let valid = slot.as_ref().is_some_and(|review| {
            review.expires > now
                && Uuid::parse_str(id).is_ok_and(|id| review.id == id)
                && review.scope == *scope
        });
        if valid {
            return Ok(slot.take().expect("validated review").schema);
        }
        if slot.as_ref().is_some_and(|review| review.expires <= now) {
            *slot = None;
        }
        Err(stale_review())
    }
}

#[cfg(any(feature = "desktop", test))]
pub(crate) struct QueryRequest<'a> {
    pub owner: &'a str,
    pub session_id: &'a str,
    pub tab_id: &'a str,
    pub sql: &'a str,
    /// `sql` with its parameter values in place.
    pub bound: &'a str,
    pub parameters: &'a Option<ParameterValues>,
    pub mode: QueryMode,
    pub selection: Option<(u32, u32)>,
}

#[cfg(any(feature = "desktop", test))]
impl QueryRequest<'_> {
    pub fn scope(&self, permit: &crate::write_policy::WritePermit) -> ReviewScope {
        ReviewScope {
            tab_id: self.tab_id.to_owned(),
            sql: self.sql.to_owned(),
            parameters: self.parameters.clone(),
            mode: self.mode,
            selection: self.selection,
            policy_revision: permit.revision(),
            lease_id: permit.lease_id(),
        }
    }
}

#[cfg(any(feature = "desktop", test))]
#[derive(Default)]
pub(crate) struct Admission {
    pub permit: Option<crate::write_policy::WritePermit>,
    pub approval: Option<ReviewScope>,
    pub protected_read: bool,
}

/// Decides whether console SQL may start. ROLLBACK is always admitted.
#[cfg(any(feature = "desktop", test))]
pub(crate) fn admit(
    sessions: &crate::session::Sessions,
    profiles: &std::sync::Arc<crate::profiles::Profiles>,
    safety: &crate::write_policy::Safety,
    profile: &crate::profiles::ConnectionProfile,
    request: &QueryRequest<'_>,
    reviewed: bool,
) -> Result<Admission, AppError> {
    use crate::console_safety;
    let engine = profile.engine;
    if console_safety::only_rollback(engine, request.bound) {
        return Ok(Admission::default());
    }
    let production = profile.environment == crate::profiles::Environment::Production;
    let target = sessions.verify_target(request.owner, request.session_id, profile, safety)?;
    let permit = || safety.write_permit(profiles.clone(), request.owner, profile, Some(&target));
    if console_safety::safe_read_or_rollback(engine, request.bound) {
        return Ok(Admission {
            // Inside an open transaction the read needs the same lease as the writes around it.
            permit: if production { permit().ok() } else { None },
            approval: None,
            protected_read: production,
        });
    }
    if sessions.read_only(request.owner, request.session_id)? {
        return Err(console_safety::read_only_error());
    }
    let permit = permit()?;
    let guarded = safety.settings(profile)?.affected_rows_limit.is_some();
    let required = guarded
        || production
            && (!console_safety::risks(engine, request.bound).is_empty()
                || console_safety::contains_commit(engine, request.bound)
                || request.mode == QueryMode::Statement
                    && crate::impact::impact_query(engine, request.sql, request.parameters)
                        .is_ok());
    if required && !reviewed {
        return Err(stale_review());
    }
    Ok(Admission {
        approval: reviewed.then(|| request.scope(&permit)),
        permit: Some(permit),
        protected_read: false,
    })
}

pub(crate) fn stale_review() -> AppError {
    AppError::new(
        "write_review_expired",
        "The write review is missing, expired, or no longer matches this SQL. Review the write again.",
        true,
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WriteReview {
    pub review_id: String,
    pub expires_in_ms: u64,
    pub confirmation_required: bool,
    pub threshold: Option<String>,
    pub guard_warning: bool,
    pub reasons: Vec<Risk>,
    pub impact: Impact,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s06_needs_review() {
        assert!(!needs_review(&[], ImpactCount::Exact(100), Some(100)));
        assert!(needs_review(&[], ImpactCount::Exact(101), Some(100)));
        assert!(needs_review(
            &[],
            ImpactCount::LowerBound(10_001),
            Some(20_000)
        ));
        assert!(needs_review(&[], ImpactCount::Estimate(1), Some(100)));
        assert!(needs_review(&[], ImpactCount::Unknown, Some(100)));
        assert!(!needs_review(&[], ImpactCount::Unknown, None));
        assert!(needs_review(
            &[Risk::DeleteWithoutWhere],
            ImpactCount::Exact(1),
            None
        ));
    }

    #[test]
    fn s06_review_scope_expiration_and_one_use() {
        let request = || ReviewScope {
            tab_id: "tab".to_owned(),
            sql: "DELETE FROM orders WHERE id = :id;".to_owned(),
            parameters: Some(
                [(
                    "id".into(),
                    crate::sql_parameters::ParameterValue::Text { value: "1".into() },
                )]
                .into(),
            ),
            mode: QueryMode::Statement,
            selection: Some((0, 34)),
            policy_revision: 6,
            lease_id: None,
        };
        let now = Instant::now();
        let schema = SchemaRevision::from_parts(["schema"]);
        let deadline = now + Duration::from_secs(65);
        let review = IssuedReview::new(request(), schema.clone(), Some(deadline), now).unwrap();
        let (id, remaining) = review.receipt(now);
        assert_eq!(remaining, 60_000);
        let mut slot = Some(review);
        let mut changed = request();
        changed.mode = QueryMode::Script;
        assert!(IssuedReview::consume(&mut slot, &id, &changed, now).is_err());
        changed = request();
        changed.sql.push_str(" DELETE FROM orders;");
        assert!(IssuedReview::consume(&mut slot, &id, &changed, now).is_err());
        changed = request();
        changed.policy_revision += 1;
        assert!(IssuedReview::consume(&mut slot, &id, &changed, now).is_err());
        changed = request();
        changed.lease_id = Some(Uuid::new_v4());
        assert!(IssuedReview::consume(&mut slot, &id, &changed, now).is_err());
        changed = request();
        changed.parameters = Some(
            [(
                "id".into(),
                crate::sql_parameters::ParameterValue::Number { value: "1".into() },
            )]
            .into(),
        );
        assert!(IssuedReview::consume(&mut slot, &id, &changed, now).is_err());
        assert_eq!(
            IssuedReview::consume(&mut slot, &id, &request(), now + Duration::from_secs(59))
                .unwrap(),
            schema
        );
        assert!(IssuedReview::consume(&mut slot, &id, &request(), now).is_err());

        let deadline = now + Duration::from_secs(2);
        let review = IssuedReview::new(request(), schema, Some(deadline), now).unwrap();
        let (id, remaining) = review.receipt(now);
        assert_eq!(remaining, 2_000);
        let mut slot = Some(review);
        assert!(IssuedReview::consume(&mut slot, &id, &request(), deadline).is_err());
        assert!(slot.is_none());
    }
}
