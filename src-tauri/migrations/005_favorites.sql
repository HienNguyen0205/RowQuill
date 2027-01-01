CREATE TABLE favorites (
    profile_id TEXT NOT NULL,
    object_key TEXT NOT NULL,
    object_json TEXT NOT NULL,
    position INTEGER NOT NULL,
    PRIMARY KEY (profile_id, object_key)
);
CREATE INDEX favorites_order ON favorites (profile_id, position);

CREATE TABLE grid_pins (
    profile_id TEXT NOT NULL,
    object_key TEXT NOT NULL,
    columns_json TEXT NOT NULL,
    PRIMARY KEY (profile_id, object_key)
);
PRAGMA user_version = 5;
