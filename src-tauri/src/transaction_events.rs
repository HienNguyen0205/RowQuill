use crate::{profiles::Engine, query::SessionStatus, sql_span::leading_keywords};
use serde::Serialize;
use std::{collections::VecDeque, time::Duration};

pub(crate) const TIMELINE_LIMIT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TxKind {
    Begin,
    Statement,
    Savepoint,
    Release,
    RollbackTo,
    Commit,
    Rollback,
    ImplicitEnd,
    Disconnect,
}

impl TxKind {
    pub(crate) fn from_sql(sql: &str, engine: Engine) -> Self {
        let [first, second, third] = leading_keywords(sql, engine);
        match [first.as_str(), second.as_str(), third.as_str()] {
            ["BEGIN", ..] | ["START", "TRANSACTION", _] => Self::Begin,
            ["SAVEPOINT", ..] => Self::Savepoint,
            ["RELEASE", ..] => Self::Release,
            ["ROLLBACK", "TO", _] | ["ROLLBACK", "WORK" | "TRANSACTION", "TO"] => Self::RollbackTo,
            ["ROLLBACK" | "ABORT", ..] => Self::Rollback,
            ["COMMIT" | "END", ..] => Self::Commit,
            _ => Self::Statement,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TxOutcome {
    Succeeded,
    Failed,
    Cancelled,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TxEvent {
    pub session_id: String,
    pub sequence: u64,
    pub kind: TxKind,
    pub outcome: TxOutcome,
    pub status: SessionStatus,
    pub elapsed_ms: u64,
}

#[derive(Clone)]
struct TxState {
    session_id: String,
    sequence: u64,
    status: SessionStatus,
}

fn reduce_tx(previous: TxState, event: &TxEvent) -> TxState {
    if previous.session_id != event.session_id || previous.sequence >= event.sequence {
        return previous;
    }
    TxState {
        session_id: previous.session_id,
        sequence: event.sequence,
        status: event.status,
    }
}

pub(crate) struct TxTimeline {
    state: TxState,
    events: VecDeque<TxEvent>,
}

impl TxTimeline {
    pub(crate) fn new(session_id: String) -> Self {
        Self {
            state: TxState {
                session_id,
                sequence: 0,
                status: SessionStatus::Idle,
            },
            events: VecDeque::new(),
        }
    }

    pub(crate) fn latest(&self) -> Option<&TxEvent> {
        self.events.back()
    }

    pub(crate) fn record(
        &mut self,
        kind: TxKind,
        outcome: TxOutcome,
        status: SessionStatus,
        elapsed: Duration,
    ) -> TxEvent {
        let kind = if kind == TxKind::Statement
            && matches!(
                self.state.status,
                SessionStatus::InTransaction | SessionStatus::FailedTransaction
            )
            && status == SessionStatus::Idle
        {
            TxKind::ImplicitEnd
        } else {
            kind
        };
        let event = TxEvent {
            session_id: self.state.session_id.clone(),
            sequence: self.state.sequence + 1,
            kind,
            outcome,
            status,
            elapsed_ms: elapsed.as_millis() as u64,
        };
        self.state = reduce_tx(self.state.clone(), &event);
        if self.events.len() == TIMELINE_LIMIT {
            self.events.pop_front();
        }
        self.events.push_back(event.clone());
        event
    }
}

#[cfg(test)]
mod tests {
    use super::{SessionStatus::*, TxKind::*, TxOutcome::*, *};

    #[test]
    fn s07_reduce_tx() {
        let mut timeline = TxTimeline::new("session-1".into());
        for (kind, outcome, status) in [
            (Begin, Succeeded, InTransaction),
            (Savepoint, Succeeded, InTransaction),
            (Statement, Failed, FailedTransaction),
            (RollbackTo, Succeeded, InTransaction),
            (Commit, Succeeded, Idle),
        ] {
            timeline.record(kind, outcome, status, Duration::ZERO);
        }
        assert_eq!(
            timeline
                .events
                .iter()
                .map(|event| event.sequence)
                .collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
        assert_eq!(timeline.events[2].status, FailedTransaction);
        assert_eq!(timeline.state.status, Idle);
        timeline.record(Begin, Succeeded, InTransaction, Duration::ZERO);
        let open = timeline.state.clone();
        let commit_lost = timeline.record(
            Commit,
            TxOutcome::Unknown,
            SessionStatus::Unknown,
            Duration::ZERO,
        );
        assert_eq!(reduce_tx(open, &commit_lost).status, SessionStatus::Unknown);
        let new_session = TxTimeline::new("session-2".into());
        assert_eq!(reduce_tx(new_session.state, &commit_lost).sequence, 0);
        let duplicate = timeline.events[0].clone();
        assert_eq!(
            reduce_tx(timeline.state, &duplicate).status,
            SessionStatus::Unknown
        );
    }

    #[test]
    fn s07_caps_history_and_records_implicit_ends() {
        let mut timeline = TxTimeline::new("session".into());
        timeline.record(Begin, Succeeded, InTransaction, Duration::ZERO);
        let ddl = timeline.record(Statement, Succeeded, Idle, Duration::ZERO);
        assert_eq!(ddl.kind, ImplicitEnd);
        for _ in 0..TIMELINE_LIMIT {
            timeline.record(Statement, Succeeded, Idle, Duration::ZERO);
        }
        assert_eq!(timeline.events.len(), TIMELINE_LIMIT);
        assert_eq!(timeline.events[0].sequence, 3);
    }

    #[test]
    fn s07_classifies_transaction_control_without_retaining_identifiers() {
        assert_eq!(
            TxKind::from_sql(
                "ROLLBACK WORK /* nested /* comment */ here */ TO SAVEPOINT sensitive;",
                Engine::Postgres
            ),
            RollbackTo
        );
        assert_eq!(
            TxKind::from_sql("# heading\nSTART TRANSACTION", Engine::Mysql),
            Begin
        );
        assert_eq!(
            TxKind::from_sql("/*!80000 COMMIT */", Engine::Mysql),
            Commit
        );
        assert_eq!(
            TxKind::from_sql("ROLLBACK TRANSACTION TO my_savepoint", Engine::Sqlite),
            RollbackTo
        );
    }
}
