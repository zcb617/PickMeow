BEGIN IMMEDIATE;

CREATE TABLE short_post_tasks (
    id INTEGER PRIMARY KEY,
    from_ms INTEGER NOT NULL,
    to_ms INTEGER NOT NULL UNIQUE CHECK(to_ms >= from_ms),
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    status TEXT NOT NULL CHECK(status IN ('running','success','partial','failed','interrupted')),
    error TEXT
) STRICT;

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

CREATE TABLE short_posts (
    post_id TEXT PRIMARY KEY,
    payload TEXT NOT NULL
) STRICT;

CREATE TABLE short_post_sources (
    post_id TEXT NOT NULL REFERENCES short_posts(post_id),
    account_id INTEGER NOT NULL REFERENCES followed_accounts(id),
    reposted_by_json TEXT,
    PRIMARY KEY(post_id, account_id)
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

PRAGMA user_version = 11;
COMMIT;
