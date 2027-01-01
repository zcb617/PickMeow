BEGIN IMMEDIATE;

CREATE TABLE x_reply_scans (
    root_id TEXT PRIMARY KEY,
    last_slot INTEGER,
    error TEXT
) STRICT;

CREATE TABLE x_replies (
    root_id TEXT NOT NULL REFERENCES x_reply_scans(root_id),
    post_id TEXT NOT NULL,
    parent_id TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY(root_id, post_id)
) STRICT;

PRAGMA user_version = 16;
COMMIT;
