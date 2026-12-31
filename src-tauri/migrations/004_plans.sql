CREATE TABLE plans (
    -- An open comparison in another tab may still refer to a deleted plan.
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    connection_id TEXT NOT NULL,
    connection_label TEXT NOT NULL,
    engine TEXT NOT NULL,
    sql TEXT NOT NULL,
    plan TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX plans_connection_idx ON plans(connection_id, engine, id DESC);
PRAGMA user_version = 4;
