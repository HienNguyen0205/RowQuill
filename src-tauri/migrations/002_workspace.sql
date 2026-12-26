CREATE TABLE workspace (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    snapshot TEXT NOT NULL
);
CREATE TABLE query_history (
    id INTEGER PRIMARY KEY,
    connection_id TEXT NOT NULL,
    connection_label TEXT NOT NULL,
    sql TEXT NOT NULL,
    started_at INTEGER NOT NULL
);
CREATE INDEX query_history_connection_idx ON query_history(connection_id, id DESC);
PRAGMA user_version = 2;
