CREATE TABLE IF NOT EXISTS tracker_projects (
    key TEXT PRIMARY KEY, name TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS tracker_project_evidence (
    block_id INTEGER PRIMARY KEY REFERENCES activity_blocks(id) ON DELETE CASCADE,
    project TEXT NOT NULL REFERENCES tracker_projects(key),
    kind TEXT NOT NULL CHECK(kind IN ('direct','candidate','linked','unrelated')),
    subject TEXT,
    attempts INTEGER NOT NULL DEFAULT 0,
    retry_after_ms INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS tracker_project_queue ON tracker_project_evidence(kind,retry_after_ms);
-- Each edit is an overlay. Removing its token exposes any earlier decision.
CREATE TABLE IF NOT EXISTS tracker_project_edits (
    sequence INTEGER PRIMARY KEY, token TEXT NOT NULL, match_key TEXT NOT NULL,
    project TEXT REFERENCES tracker_projects(key)
);
CREATE INDEX IF NOT EXISTS tracker_project_match ON tracker_project_edits(match_key,sequence DESC);
CREATE INDEX IF NOT EXISTS tracker_project_undo ON tracker_project_edits(token);
CREATE VIEW IF NOT EXISTS tracker_project_base AS SELECT b.*, e.project AS suggested_project,
    e.kind AS project_kind,
    CASE WHEN e.subject IS NOT NULL THEN 'subject:' || e.subject
         WHEN length(trim(b.window_title)) >= 8 AND lower(trim(b.window_title)) NOT IN ('google chrome','mozilla firefox','new window','untitled')
         THEN 'title:' || json_array(coalesce(b.bundle_id,b.app_name),coalesce(b.domain,''),lower(trim(b.window_title))) END AS project_match
    FROM activity_blocks b LEFT JOIN tracker_project_evidence e ON e.block_id=b.id;
CREATE VIEW IF NOT EXISTS tracker_history AS SELECT b.*,
    CASE WHEN edit.sequence IS NOT NULL THEN edit.project
         WHEN b.project_kind='direct' OR (b.project_kind='linked' AND b.activity='Work') THEN b.suggested_project END AS project_key,
    CASE WHEN edit.sequence IS NOT NULL THEN 'manual'
         WHEN b.project_kind='direct' THEN 'direct'
         WHEN b.project_kind='linked' AND b.activity='Work' THEN 'inferred' END AS project_source
    FROM tracker_project_base b LEFT JOIN tracker_project_edits edit ON b.activity NOT IN ('AFK','OFF','Break') AND edit.sequence=coalesce(
       (SELECT sequence FROM tracker_project_edits WHERE match_key='block:' || b.id ORDER BY sequence DESC LIMIT 1),
       (SELECT sequence FROM tracker_project_edits WHERE match_key=b.project_match ORDER BY sequence DESC LIMIT 1));
CREATE VIEW IF NOT EXISTS tracker_jobs AS
 SELECT block_id,attempts,retry_after_ms FROM interval_jobs
 UNION ALL
 SELECT e.block_id,e.attempts,e.retry_after_ms FROM tracker_project_evidence e
 JOIN tracker_history h ON h.id=e.block_id
 WHERE e.kind='candidate' AND h.activity='Work' AND h.end_ms>h.start_ms AND h.project_source IS NULL;
PRAGMA user_version=4;
