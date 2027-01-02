
CREATE TABLE trusted_targets (
    profile_id TEXT PRIMARY KEY NOT NULL,
    identity_json TEXT NOT NULL
);
CREATE TABLE safety_policies (
    profile_id TEXT PRIMARY KEY NOT NULL,
    affected_rows_limit INTEGER,
    idle_minutes INTEGER NOT NULL DEFAULT 5 CHECK (idle_minutes BETWEEN 1 AND 60),
    audit_enabled INTEGER NOT NULL DEFAULT 0,
    masking_json TEXT NOT NULL DEFAULT 'null',
    masking_review_required INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE audit_events (
    id INTEGER PRIMARY KEY,
    operation_id TEXT NOT NULL,
    profile_id TEXT NOT NULL,
    occurred_at INTEGER NOT NULL,
    engine TEXT NOT NULL,
    kind TEXT NOT NULL,
    phase TEXT NOT NULL,
    outcome TEXT NOT NULL,
    duration_ms INTEGER,
    affected_rows TEXT,
    UNIQUE (operation_id, phase)
);
CREATE TABLE masked_drafts (
    profile_id TEXT NOT NULL,
    draft_id TEXT NOT NULL,
    draft_json TEXT NOT NULL,
    PRIMARY KEY (profile_id, draft_id)
);
CREATE INDEX audit_events_profile_idx ON audit_events(profile_id, id DESC);
PRAGMA user_version = 7;
