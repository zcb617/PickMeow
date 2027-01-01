BEGIN IMMEDIATE;
ALTER TABLE x_reply_scans ADD COLUMN last_attempt_ms INTEGER;
ALTER TABLE x_reply_scans ADD COLUMN platform_count INTEGER;
ALTER TABLE x_reply_scans ADD COLUMN finished INTEGER NOT NULL DEFAULT 0 CHECK (finished IN (0,1));
UPDATE x_reply_scans SET last_attempt_ms=last_slot;
PRAGMA user_version = 17;
COMMIT;
