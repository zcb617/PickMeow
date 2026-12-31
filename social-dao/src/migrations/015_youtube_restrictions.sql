BEGIN IMMEDIATE;
ALTER TABLE youtube_attempts ADD COLUMN restrictions TEXT NOT NULL DEFAULT '[]'
    CHECK(json_valid(restrictions) AND json_type(restrictions)='array');
PRAGMA user_version = 15;
COMMIT;
