CREATE TABLE profiles (
    id TEXT PRIMARY KEY NOT NULL,
    label TEXT NOT NULL,
    profile_json TEXT NOT NULL
);
PRAGMA user_version = 1;
