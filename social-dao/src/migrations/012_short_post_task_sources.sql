BEGIN IMMEDIATE;

-- V11 treated every task as a scheduled window. Keep IDs and dependent rows
-- while moving the slot uniqueness to a scheduled-only index.
ALTER TABLE short_post_tasks RENAME TO old_short_post_tasks;
ALTER TABLE short_post_task_authors RENAME TO old_short_post_task_authors;
ALTER TABLE short_post_metrics RENAME TO old_short_post_metrics;
DROP INDEX short_post_open_tasks;

CREATE TABLE short_post_tasks (
    id INTEGER PRIMARY KEY,
    from_ms INTEGER NOT NULL,
    to_ms INTEGER NOT NULL CHECK(to_ms >= from_ms),
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    status TEXT NOT NULL CHECK(status IN ('running','success','partial','failed','interrupted')),
    error TEXT,
    trigger TEXT NOT NULL DEFAULT 'scheduled' CHECK(trigger IN ('scheduled','manual')),
    post_id TEXT CHECK(post_id IS NULL OR trigger='manual')
) STRICT;
CREATE UNIQUE INDEX short_post_scheduled_slots ON short_post_tasks(to_ms) WHERE trigger='scheduled';
CREATE INDEX short_post_open_tasks ON short_post_tasks(id) WHERE status='running';

CREATE TABLE short_post_task_authors (
    task_id INTEGER NOT NULL REFERENCES short_post_tasks(id),
    account_id INTEGER NOT NULL REFERENCES followed_accounts(id),
    handle TEXT NOT NULL,
    from_ms INTEGER NOT NULL,
    status TEXT CHECK(status IN ('running','success','failed','interrupted')),
    added INTEGER NOT NULL DEFAULT 0,
    error TEXT,
    PRIMARY KEY(task_id, account_id)
) STRICT;

CREATE TABLE short_post_metrics (
    task_id INTEGER NOT NULL,
    account_id INTEGER NOT NULL,
    post_id TEXT NOT NULL REFERENCES short_posts(post_id),
    observed_ms INTEGER NOT NULL,
    metrics_json TEXT NOT NULL,
    PRIMARY KEY(task_id, account_id, post_id),
    FOREIGN KEY(task_id, account_id) REFERENCES short_post_task_authors(task_id, account_id)
) STRICT;

INSERT INTO short_post_tasks(id,from_ms,to_ms,started_ms,ended_ms,status,error)
SELECT id,from_ms,to_ms,started_ms,ended_ms,status,error FROM old_short_post_tasks;
INSERT INTO short_post_task_authors SELECT * FROM old_short_post_task_authors;
INSERT INTO short_post_metrics SELECT * FROM old_short_post_metrics;
DROP TABLE old_short_post_metrics;
DROP TABLE old_short_post_task_authors;
DROP TABLE old_short_post_tasks;

PRAGMA user_version = 12;
COMMIT;
