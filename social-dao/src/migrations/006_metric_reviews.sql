BEGIN IMMEDIATE;
ALTER TABLE metric_snapshots ADD COLUMN slot_ms INTEGER;
ALTER TABLE metric_snapshots ADD COLUMN run_id INTEGER REFERENCES batch_runs(id);
ALTER TABLE metric_snapshots ADD COLUMN origin TEXT;
CREATE UNIQUE INDEX observed_slot ON metric_snapshots(article_id,slot_ms) WHERE slot_ms IS NOT NULL;
ALTER TABLE batch_runs ADD COLUMN review_plan INTEGER;
CREATE TABLE metric_reviews (
    run_id INTEGER REFERENCES batch_runs(id),
    article_id TEXT NOT NULL REFERENCES articles(article_id) ON DELETE CASCADE,
    at_ms INTEGER NOT NULL,
    outcome TEXT NOT NULL CHECK(outcome IN ('success','failed','skipped')),
    message TEXT,
    UNIQUE(run_id,article_id)
) STRICT;
PRAGMA user_version = 6;
COMMIT;
