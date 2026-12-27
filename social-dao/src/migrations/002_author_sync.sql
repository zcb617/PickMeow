-- Never infer completed coverage from article publication or import times.
BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS author_sync (
    handle TEXT PRIMARY KEY NOT NULL COLLATE NOCASE,
    initial_from_ms INTEGER NOT NULL,
    through_ms INTEGER,
    CHECK (through_ms IS NULL OR through_ms >= initial_from_ms)
) STRICT;
PRAGMA user_version = 2;
COMMIT;
