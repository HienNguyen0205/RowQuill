CREATE TABLE productivity (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    settings TEXT NOT NULL
);
PRAGMA user_version = 3;
