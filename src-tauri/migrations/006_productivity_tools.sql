CREATE TABLE parameter_presets (
    id TEXT PRIMARY KEY,
    profile_id TEXT NOT NULL,
    scope_key TEXT NOT NULL,
    name TEXT NOT NULL,
    name_key TEXT NOT NULL,
    values_json TEXT NOT NULL,
    UNIQUE(profile_id, scope_key, name_key)
);

CREATE TABLE query_templates (
    id TEXT PRIMARY KEY,
    template_json TEXT NOT NULL
);

CREATE TABLE query_runs (
    run_id TEXT PRIMARY KEY,
    history_id INTEGER NOT NULL UNIQUE REFERENCES query_history(id) ON DELETE CASCADE,
    status TEXT NOT NULL,
    duration_ms INTEGER,
    displayed_rows TEXT,
    affected_rows TEXT,
    truncated INTEGER,
    error_code TEXT,
    statements_json TEXT
);
CREATE INDEX query_history_started_idx ON query_history(started_at DESC, id DESC);
CREATE INDEX query_history_connection_started_idx ON query_history(connection_id, started_at DESC, id DESC);
CREATE INDEX query_runs_status_idx ON query_runs(status, history_id);

PRAGMA user_version = 6;
