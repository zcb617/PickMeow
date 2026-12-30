BEGIN IMMEDIATE;
ALTER TABLE followed_accounts ADD COLUMN youtube_enabled_ms INTEGER
    CHECK(youtube_enabled_ms IS NULL OR (platform='youtube' AND collection_enabled=1));
ALTER TABLE short_posts ADD COLUMN favorite_ms INTEGER;

CREATE TABLE youtube_channel_sync (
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

CREATE TABLE youtube_videos (
    video_id TEXT PRIMARY KEY CHECK(length(video_id)>0),
    channel_id TEXT NOT NULL CHECK(length(channel_id)>0),
    channel_handle_key TEXT CHECK(length(channel_handle_key)>0),
    channel_name TEXT NOT NULL,
    title TEXT NOT NULL,
    published_date TEXT NOT NULL CHECK(
        published_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'
        AND date(published_date,'+0 days') IS published_date),
    source_url TEXT NOT NULL,
    duration_ms INTEGER CHECK(duration_ms>=0),
    cover BLOB,
    transcript TEXT NOT NULL CHECK(length(trim(transcript))>0),
    language TEXT,
    segments TEXT NOT NULL CHECK(json_valid(segments) AND json_type(segments)='array'),
    search_text TEXT,
    favorite_ms INTEGER
) STRICT;
CREATE INDEX youtube_videos_published ON youtube_videos(published_date DESC,video_id);
CREATE INDEX youtube_videos_channel ON youtube_videos(channel_id,published_date DESC,video_id);
CREATE INDEX youtube_videos_channel_handle ON youtube_videos(channel_handle_key,channel_id)
    WHERE channel_handle_key IS NOT NULL;

CREATE TABLE youtube_metrics (
    id INTEGER PRIMARY KEY,
    video_id TEXT NOT NULL REFERENCES youtube_videos(video_id),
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
    UNIQUE(video_id,planned_ms)
) STRICT;
CREATE INDEX youtube_metrics_history ON youtube_metrics(video_id,observed_ms DESC,id DESC);

CREATE TABLE youtube_tasks (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL CHECK(kind IN ('channels','link','metrics')),
    trigger TEXT NOT NULL CHECK(trigger IN ('manual','scheduled','retry')),
    source_task_id INTEGER REFERENCES youtube_tasks(id),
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
CREATE INDEX youtube_tasks_history ON youtube_tasks(started_ms DESC,id DESC);

CREATE TABLE youtube_attempts (
    task_id INTEGER NOT NULL REFERENCES youtube_tasks(id),
    sequence INTEGER NOT NULL CHECK(sequence>0),
    stage TEXT NOT NULL CHECK(stage IN ('channel','transcript','metrics')),
    account_id INTEGER REFERENCES followed_accounts(id),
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
    complete_scan INTEGER NOT NULL DEFAULT 0 CHECK(complete_scan IN (0,1)),
    failures TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(failures) AND json_type(failures)='array'),
    reason TEXT,
    PRIMARY KEY(task_id,sequence),
    CHECK((from_date IS NULL)=(to_date IS NULL) AND from_date<=to_date),
    CHECK((stage='channel' AND account_id IS NOT NULL AND from_date IS NOT NULL)
       OR (stage IN ('transcript','metrics') AND video_id IS NOT NULL)),
    CHECK(complete_scan=0 OR stage='channel')
) STRICT;
CREATE INDEX youtube_attempts_channel ON youtube_attempts(account_id,from_date,to_date)
    WHERE stage='channel' AND status='success' AND complete_scan=1;

PRAGMA user_version = 13;
COMMIT;
