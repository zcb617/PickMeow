BEGIN IMMEDIATE;
CREATE TABLE batch_runs (
    id INTEGER PRIMARY KEY,
    snapshot TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('running','finished','stopped','interrupted')),
    ended_ms INTEGER
) STRICT;
CREATE TABLE batch_attempts (
    run_id INTEGER NOT NULL REFERENCES batch_runs(id),
    sequence INTEGER NOT NULL,
    detail TEXT NOT NULL,
    screenshots TEXT NOT NULL,
    PRIMARY KEY(run_id, sequence)
) STRICT;
-- Older versions only stored the last error, never a complete round.
CREATE TABLE prior_sync_errors (
    account_id INTEGER PRIMARY KEY REFERENCES followed_accounts(id),
    attempted_ms INTEGER NOT NULL,
    message TEXT NOT NULL
) STRICT;
INSERT INTO prior_sync_errors
SELECT s.account_id,s.last_attempt_ms,s.last_error FROM account_sync s
JOIN followed_accounts a ON s.account_id=a.id
WHERE a.platform='x' AND s.content_type='article' AND s.last_error IS NOT NULL AND s.last_attempt_ms IS NOT NULL;
PRAGMA user_version = 4;
COMMIT;
