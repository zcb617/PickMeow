BEGIN IMMEDIATE;
CREATE TABLE followed_accounts (
    id INTEGER PRIMARY KEY,
    platform TEXT NOT NULL CHECK(platform IN ('x','youtube')),
    platform_user_id TEXT,
    handle TEXT NOT NULL,
    handle_key TEXT NOT NULL,
    display_name TEXT NOT NULL,
    profile_url TEXT NOT NULL,
    avatar_url TEXT,
    notes TEXT NOT NULL DEFAULT '',
    is_following INTEGER NOT NULL CHECK(is_following IN (0,1)),
    collection_enabled INTEGER NOT NULL CHECK(collection_enabled IN (0,1) AND collection_enabled <= is_following),
    created_ms INTEGER NOT NULL DEFAULT (CAST(unixepoch('subsec') * 1000 AS INTEGER)),
    updated_ms INTEGER NOT NULL DEFAULT (CAST(unixepoch('subsec') * 1000 AS INTEGER)),
    UNIQUE(platform, handle_key),
    UNIQUE(platform, platform_user_id)
) STRICT;
CREATE TABLE account_sync (
    account_id INTEGER NOT NULL REFERENCES followed_accounts(id),
    content_type TEXT NOT NULL,
    initial_from_ms INTEGER NOT NULL,
    through_ms INTEGER,
    last_attempt_ms INTEGER,
    last_error TEXT,
    PRIMARY KEY(account_id, content_type),
    CHECK(through_ms IS NULL OR through_ms >= initial_from_ms)
) STRICT;
-- The bundled roster is applied once by AccountService. A checkpoint alone is not a follow.
CREATE TABLE account_seed (version INTEGER PRIMARY KEY CHECK(version=1)) STRICT;
INSERT INTO followed_accounts(platform,handle,handle_key,display_name,profile_url,is_following,collection_enabled)
SELECT 'x',handle,lower(handle),handle,'https://x.com/' || handle,0,0 FROM author_sync;
INSERT INTO account_sync(account_id,content_type,initial_from_ms,through_ms)
SELECT a.id,'article',s.initial_from_ms,s.through_ms FROM author_sync s
JOIN followed_accounts a ON a.platform='x' AND a.handle_key=lower(s.handle);
DROP TABLE author_sync;
PRAGMA user_version = 3;
COMMIT;
