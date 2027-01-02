ALTER TABLE safety_policies ADD COLUMN views_revision INTEGER NOT NULL DEFAULT 0;

CREATE TABLE view_rules (
    profile_id TEXT NOT NULL,
    source_key TEXT NOT NULL,
    revision INTEGER NOT NULL,
    rules_json TEXT NOT NULL,
    PRIMARY KEY (profile_id, source_key, revision)
);

CREATE TABLE dashboards (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE widgets (
    id TEXT PRIMARY KEY NOT NULL,
    dashboard_id TEXT NOT NULL REFERENCES dashboards(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    widget_json TEXT NOT NULL
);
CREATE INDEX widgets_dashboard_position_idx ON widgets (dashboard_id, position);

PRAGMA user_version = 8;
