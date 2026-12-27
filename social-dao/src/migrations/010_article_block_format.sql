BEGIN IMMEDIATE;

ALTER TABLE blocks ADD COLUMN format_json TEXT;
ALTER TABLE article_version_blocks ADD COLUMN format_json TEXT;

PRAGMA user_version = 10;
COMMIT;
