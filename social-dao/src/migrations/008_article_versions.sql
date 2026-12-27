BEGIN IMMEDIATE;

CREATE TABLE article_versions (
    version_id INTEGER PRIMARY KEY,
    article_id TEXT NOT NULL REFERENCES articles(article_id) ON DELETE CASCADE,
    collected_ms INTEGER,
    collected_raw TEXT,
    source_url TEXT NOT NULL,
    author_handle TEXT NOT NULL COLLATE NOCASE,
    author_name TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    excerpt TEXT,
    content_state TEXT NOT NULL CHECK (content_state IN ('full', 'unverified', 'excerpt')),
    published_ms INTEGER,
    published_raw TEXT,
    archive_root TEXT NOT NULL,
    relative_dir TEXT NOT NULL
) STRICT;

CREATE INDEX article_versions_by_article
    ON article_versions(article_id, collected_ms DESC, version_id DESC);

CREATE TABLE article_version_blocks (
    version_id INTEGER NOT NULL REFERENCES article_versions(version_id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position >= 0),
    kind TEXT NOT NULL CHECK (kind IN ('text', 'image', 'video')),
    text_content TEXT,
    relative_file TEXT,
    source_url TEXT,
    missing_reason TEXT,
    PRIMARY KEY (version_id, position),
    CHECK ((kind = 'text' AND text_content IS NOT NULL AND relative_file IS NULL AND missing_reason IS NULL)
        OR (kind IN ('image', 'video') AND (relative_file IS NOT NULL OR missing_reason IS NOT NULL)))
) STRICT;

ALTER TABLE articles ADD COLUMN current_version_id INTEGER REFERENCES article_versions(version_id);

INSERT INTO article_versions (
    article_id, collected_ms, collected_raw, source_url, author_handle, author_name,
    title, body, excerpt, content_state, published_ms, published_raw, archive_root, relative_dir
)
SELECT
    a.article_id,
    CASE WHEN a.content_state != 'excerpt' THEN (
        SELECT s.collected_ms FROM metric_snapshots s
        WHERE s.article_id = a.article_id
          AND (s.origin IS NULL OR s.origin = 'initial')
        ORDER BY s.collected_ms DESC
        LIMIT 1
    ) END,
    CASE WHEN a.content_state != 'excerpt' THEN (
        SELECT s.collected_raw FROM metric_snapshots s
        WHERE s.article_id = a.article_id
          AND (s.origin IS NULL OR s.origin = 'initial')
        ORDER BY s.collected_ms DESC
        LIMIT 1
    ) END,
    a.source_url, a.author_handle, a.author_name,
    a.title, a.body, a.excerpt, a.content_state,
    a.published_ms, a.published_raw, a.archive_root, a.relative_dir
FROM articles a
ORDER BY a.rowid;

UPDATE articles
SET current_version_id = (
    SELECT v.version_id FROM article_versions v
    WHERE v.article_id = articles.article_id
    ORDER BY v.version_id DESC
    LIMIT 1
);

INSERT INTO article_version_blocks (
    version_id, position, kind, text_content, relative_file, source_url, missing_reason
)
SELECT
    a.current_version_id, b.position, b.kind, b.text_content, b.relative_file, b.source_url, b.missing_reason
FROM blocks b
JOIN articles a ON a.article_id = b.article_id
WHERE a.current_version_id IS NOT NULL;

PRAGMA user_version = 8;
COMMIT;
