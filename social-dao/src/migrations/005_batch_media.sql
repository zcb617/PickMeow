BEGIN IMMEDIATE;
ALTER TABLE batch_runs ADD COLUMN media_plan INTEGER;
ALTER TABLE batch_runs ADD COLUMN media_saved INTEGER NOT NULL DEFAULT 0;
ALTER TABLE batch_attempts ADD COLUMN media_indexed INTEGER NOT NULL DEFAULT 1;
UPDATE batch_attempts SET media_indexed=0 WHERE json_extract(detail,'$.report.partial')>0;
CREATE TABLE batch_media (
    run_id INTEGER NOT NULL,
    sequence INTEGER NOT NULL,
    article_id TEXT NOT NULL REFERENCES articles(article_id),
    remaining INTEGER NOT NULL CHECK(remaining>=0),
    PRIMARY KEY(run_id,article_id),
    FOREIGN KEY(run_id,sequence) REFERENCES batch_attempts(run_id,sequence)
) STRICT;
CREATE INDEX batch_media_article ON batch_media(article_id);
PRAGMA user_version = 5;
COMMIT;
