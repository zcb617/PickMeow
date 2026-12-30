BEGIN IMMEDIATE;
CREATE TABLE youtube_channel_profiles (
    channel_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    avatar_data_url TEXT
) STRICT;
PRAGMA user_version = 14;
COMMIT;
