ALTER TABLE safety_policies ADD COLUMN allow_original_backup INTEGER;

CREATE TABLE diagram_layouts (
    profile_id TEXT NOT NULL,
    target_key TEXT NOT NULL,
    scope_key TEXT NOT NULL,
    layout_json TEXT NOT NULL,
    PRIMARY KEY (profile_id, target_key, scope_key)
);

CREATE TABLE query_designs (
    profile_id TEXT NOT NULL,
    target_key TEXT NOT NULL,
    scope_key TEXT NOT NULL,
    model_json TEXT NOT NULL,
    PRIMARY KEY (profile_id, target_key, scope_key)
);

PRAGMA user_version = 9;
