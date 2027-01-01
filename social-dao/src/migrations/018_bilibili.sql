BEGIN IMMEDIATE;
-- Defer NO ACTION references while replacing their parent without changing IDs.
PRAGMA defer_foreign_keys = ON;
-- DROP of the parent cascades to this existing child; preserve and restore it.
CREATE TEMP TABLE preserved_youtube_sync AS SELECT * FROM youtube_channel_sync;
CREATE TABLE followed_accounts_v18 (
    id INTEGER PRIMARY KEY,
    platform TEXT NOT NULL CHECK(platform IN ('x','youtube','bilibili')),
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
    youtube_enabled_ms INTEGER CHECK(youtube_enabled_ms IS NULL OR (platform='youtube' AND collection_enabled=1)),
    bilibili_enabled_ms INTEGER CHECK(bilibili_enabled_ms IS NULL OR (platform='bilibili' AND collection_enabled=1)),
    UNIQUE(platform, handle_key),
    UNIQUE(platform, platform_user_id)
) STRICT;

INSERT INTO followed_accounts_v18(
    id,platform,platform_user_id,handle,handle_key,display_name,profile_url,avatar_url,notes,
    is_following,collection_enabled,created_ms,updated_ms,youtube_enabled_ms)
SELECT id,platform,platform_user_id,handle,handle_key,display_name,profile_url,avatar_url,notes,
    is_following,collection_enabled,created_ms,updated_ms,youtube_enabled_ms FROM followed_accounts;
DROP TABLE followed_accounts;
ALTER TABLE followed_accounts_v18 RENAME TO followed_accounts;
INSERT INTO youtube_channel_sync SELECT * FROM preserved_youtube_sync;
DROP TABLE preserved_youtube_sync;

CREATE TABLE bilibili_channel_sync (
    account_id INTEGER PRIMARY KEY REFERENCES followed_accounts(id) ON DELETE CASCADE,
    initial_from_date TEXT NOT NULL CHECK(
        initial_from_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'
        AND date(initial_from_date,'+0 days') IS initial_from_date),
    through_date TEXT CHECK(through_date IS NULL OR (
        through_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'
        AND date(through_date,'+0 days') IS through_date AND through_date>=initial_from_date)),
    last_attempt_ms INTEGER NOT NULL,
    last_error TEXT
) STRICT;

CREATE TABLE bilibili_channel_profiles (
    channel_id TEXT PRIMARY KEY CHECK(length(channel_id)>0),
    name TEXT NOT NULL,
    avatar_data_url TEXT
) STRICT;

CREATE TABLE bilibili_videos (
    bvid TEXT PRIMARY KEY CHECK(length(bvid)=12 AND bvid GLOB 'BV*' AND substr(bvid,3) NOT GLOB '*[^A-Za-z0-9]*'),
    channel_id TEXT NOT NULL CHECK(length(channel_id)>0),
    channel_name TEXT NOT NULL,
    title TEXT NOT NULL,
    published_date TEXT NOT NULL CHECK(
        published_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'
        AND date(published_date,'+0 days') IS published_date),
    source_url TEXT NOT NULL,
    duration_ms INTEGER CHECK(duration_ms>=0),
    cover BLOB,
    part_count INTEGER NOT NULL CHECK(part_count>=1),
    favorite_ms INTEGER
) STRICT;
CREATE INDEX bilibili_videos_published ON bilibili_videos(published_date DESC,bvid);
CREATE INDEX bilibili_videos_channel ON bilibili_videos(channel_id,published_date DESC,bvid);

CREATE TABLE bilibili_video_parts (
    bvid TEXT NOT NULL REFERENCES bilibili_videos(bvid) ON DELETE CASCADE,
    part INTEGER NOT NULL CHECK(part>=1),
    video_id TEXT NOT NULL UNIQUE CHECK(video_id=CASE WHEN part=1 THEN bvid ELSE bvid||'_p'||part END),
    part_title TEXT NOT NULL,
    source_url TEXT NOT NULL,
    duration_ms INTEGER CHECK(duration_ms>=0),
    transcript TEXT CHECK(transcript IS NULL OR length(trim(transcript))>0),
    language TEXT,
    segments TEXT CHECK(segments IS NULL OR (json_valid(segments) AND json_type(segments)='array')),
    search_text TEXT,
    collected_ms INTEGER,
    PRIMARY KEY(bvid,part),
    CHECK((collected_ms IS NULL)=(transcript IS NULL))
) STRICT;

CREATE TABLE bilibili_metrics (
    id INTEGER PRIMARY KEY,
    bvid TEXT NOT NULL REFERENCES bilibili_videos(bvid) ON DELETE CASCADE,
    observed_ms INTEGER NOT NULL,
    planned_ms INTEGER,
    observed_date TEXT CHECK(observed_date IS NULL OR (
        observed_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'
        AND date(observed_date,'+0 days') IS observed_date)),
    views INTEGER CHECK(views>=0),
    likes INTEGER CHECK(likes>=0),
    comments INTEGER CHECK(comments>=0),
    CHECK(views IS NOT NULL OR likes IS NOT NULL OR comments IS NOT NULL),
    CHECK((planned_ms IS NULL)=(observed_date IS NULL)),
    UNIQUE(bvid,planned_ms)
) STRICT;
CREATE INDEX bilibili_metrics_history ON bilibili_metrics(bvid,observed_ms DESC,id DESC);

CREATE TABLE bilibili_tasks (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL CHECK(kind IN ('channels','link','part','metrics')),
    trigger TEXT NOT NULL CHECK(trigger IN ('manual','scheduled','retry')),
    source_task_id INTEGER REFERENCES bilibili_tasks(id) ON DELETE CASCADE,
    planned_ms INTEGER UNIQUE,
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    status TEXT NOT NULL CHECK(status IN ('running','success','partial','failed','interrupted','skipped')),
    error TEXT,
    CHECK(status='interrupted' OR (status='running')=(ended_ms IS NULL)),
    CHECK((trigger='retry')=(source_task_id IS NOT NULL)),
    CHECK((trigger='scheduled')=(planned_ms IS NOT NULL)),
    CHECK(planned_ms IS NULL OR kind='channels')
) STRICT;
CREATE INDEX bilibili_tasks_history ON bilibili_tasks(started_ms DESC,id DESC);

CREATE TABLE bilibili_attempts (
    task_id INTEGER NOT NULL REFERENCES bilibili_tasks(id) ON DELETE CASCADE,
    sequence INTEGER NOT NULL CHECK(sequence>0),
    stage TEXT NOT NULL CHECK(stage IN ('channel','transcript','metrics')),
    account_id INTEGER REFERENCES followed_accounts(id) ON DELETE CASCADE,
    channel_id TEXT,
    video_id TEXT,
    target_name TEXT NOT NULL,
    from_date TEXT CHECK(from_date IS NULL OR (
        from_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'
        AND date(from_date,'+0 days') IS from_date)),
    to_date TEXT CHECK(to_date IS NULL OR (
        to_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'
        AND date(to_date,'+0 days') IS to_date)),
    automatic_retry INTEGER NOT NULL CHECK(automatic_retry IN (0,1)),
    status TEXT NOT NULL CHECK(status IN ('pending','running','success','partial','failed','interrupted','skipped')),
    added INTEGER NOT NULL DEFAULT 0 CHECK(added>=0),
    placeholders_added INTEGER NOT NULL DEFAULT 0 CHECK(placeholders_added>=0),
    restrictions TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(restrictions) AND json_type(restrictions)='array'),
    complete_scan INTEGER NOT NULL DEFAULT 0 CHECK(complete_scan IN (0,1)),
    failures TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(failures) AND json_type(failures)='array'),
    reason TEXT,
    PRIMARY KEY(task_id,sequence),
    CHECK((from_date IS NULL)=(to_date IS NULL) AND from_date<=to_date),
    CHECK((stage='channel' AND account_id IS NOT NULL AND from_date IS NOT NULL)
       OR (stage IN ('transcript','metrics') AND video_id IS NOT NULL)),
    CHECK(complete_scan=0 OR stage='channel')
) STRICT;
CREATE INDEX bilibili_attempts_channel ON bilibili_attempts(account_id,from_date,to_date)
    WHERE stage='channel' AND status='success' AND complete_scan=1;

-- Validate the restored references before clearing SQLite's deferred DROP counter.
-- A violation aborts this transaction, including the copied data and version change.
CREATE TEMP TABLE bilibili_fk_guard (violations INTEGER CHECK(violations=0));
INSERT INTO bilibili_fk_guard SELECT count(*) FROM pragma_foreign_key_check;
DROP TABLE bilibili_fk_guard;
PRAGMA defer_foreign_keys = OFF;
PRAGMA user_version = 18;
COMMIT;
