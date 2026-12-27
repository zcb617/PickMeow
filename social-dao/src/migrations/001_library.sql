-- V0.1 本地归档初始模型，仅对未初始化的数据库执行。
-- 应用每次打开连接均须启用外键。时间戳单位为 UTC 毫秒，原始时间另存。
PRAGMA foreign_keys = ON;
BEGIN;

CREATE TABLE articles (
    article_id TEXT PRIMARY KEY NOT NULL CHECK (article_id <> '' AND article_id NOT GLOB '*[^0-9]*'),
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
CREATE INDEX by_publication ON articles(published_ms DESC, article_id);
CREATE INDEX by_author ON articles(author_handle, published_ms DESC);

-- 媒体位置按块序号保存，不能用文件名连续性判断是否缺件。
CREATE TABLE blocks (
    article_id TEXT NOT NULL REFERENCES articles(article_id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position >= 0),
    kind TEXT NOT NULL CHECK (kind IN ('text', 'image', 'video')),
    text_content TEXT,
    relative_file TEXT,
    source_url TEXT,
    missing_reason TEXT,
    PRIMARY KEY (article_id, position),
    CHECK ((kind = 'text' AND text_content IS NOT NULL AND relative_file IS NULL AND missing_reason IS NULL)
        OR (kind IN ('image', 'video') AND (relative_file IS NOT NULL OR missing_reason IS NOT NULL)))
) STRICT;

-- 未能取得精确整数时保留 NULL 和原始展示串，避免误当 0。
CREATE TABLE metric_snapshots (
    article_id TEXT NOT NULL REFERENCES articles(article_id) ON DELETE CASCADE,
    collected_ms INTEGER NOT NULL,
    collected_raw TEXT NOT NULL,
    views INTEGER CHECK (views >= 0),
    likes INTEGER CHECK (likes >= 0),
    bookmarks INTEGER CHECK (bookmarks >= 0),
    replies INTEGER CHECK (replies >= 0),
    reposts INTEGER CHECK (reposts >= 0),
    metrics_raw TEXT NOT NULL,
    PRIMARY KEY (article_id, collected_ms)
) STRICT;

-- 个人选择不参与归档覆盖；有收藏时禁止直接删除文章。
CREATE TABLE favorites (
    article_id TEXT PRIMARY KEY NOT NULL REFERENCES articles(article_id) ON DELETE RESTRICT,
    saved_ms INTEGER NOT NULL
) STRICT;

-- 列表只取最近一次实际观测。无快照的摘录也必须可见。
CREATE VIEW inbox AS
SELECT a.article_id, a.author_handle, a.author_name, a.title, a.published_ms, a.published_raw,
       a.content_state, s.collected_ms, s.views, s.likes, s.bookmarks, s.replies, s.reposts,
       f.article_id IS NOT NULL AS is_favorite,
       EXISTS (SELECT 1 FROM blocks b WHERE b.article_id = a.article_id
               AND b.missing_reason IS NOT NULL) AS has_missing_media
FROM articles a
LEFT JOIN favorites f ON f.article_id = a.article_id
LEFT JOIN metric_snapshots s ON s.article_id = a.article_id
    AND s.collected_ms = (SELECT MAX(m.collected_ms) FROM metric_snapshots m
                          WHERE m.article_id = a.article_id);

PRAGMA user_version = 1;
COMMIT;
