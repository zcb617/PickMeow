BEGIN IMMEDIATE;
CREATE TABLE manual_tasks (
    id INTEGER PRIMARY KEY,
    started_ms INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('article','author','media')),
    target TEXT NOT NULL,
    article_id TEXT,
    outcome TEXT NOT NULL CHECK(outcome IN ('success','failed','partial')),
    summary TEXT NOT NULL,
    message TEXT
) STRICT;
PRAGMA user_version = 7;
COMMIT;
