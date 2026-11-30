-- Idempotent schema-2 repair, also safe on an open database from the old build.
CREATE TABLE IF NOT EXISTS classification_evidence (
 block_id INTEGER PRIMARY KEY REFERENCES activity_blocks(id) ON DELETE CASCADE,
 titles INTEGER NOT NULL
);
DROP TRIGGER IF EXISTS interval_pending_insert;
DROP TRIGGER IF EXISTS interval_pending_update;
CREATE TRIGGER interval_pending_insert AFTER INSERT ON activity_blocks BEGIN
 INSERT OR IGNORE INTO interval_jobs(block_id)
 SELECT id FROM activity_blocks WHERE id=NEW.id AND activity='UNKNOWN'
 AND source NOT IN ('manual','correction') AND end_ms>start_ms;
END;
CREATE TRIGGER interval_pending_update AFTER UPDATE OF activity,end_ms,start_ms,source ON activity_blocks BEGIN
 INSERT OR IGNORE INTO interval_jobs(block_id)
 SELECT id FROM activity_blocks WHERE id=NEW.id AND activity='UNKNOWN'
 AND source NOT IN ('manual','correction') AND end_ms>start_ms;
 DELETE FROM interval_jobs WHERE block_id=NEW.id AND NOT EXISTS (
 SELECT 1 FROM activity_blocks WHERE id=NEW.id AND activity='UNKNOWN'
 AND source NOT IN ('manual','correction') AND end_ms>start_ms);
END;
UPDATE activity_blocks SET activity='AFK',source='native',subcategory=NULL,off_reason='screen-locked'
 WHERE (lower(app_name)='loginwindow' OR bundle_id='com.apple.loginwindow')
 AND activity NOT IN ('AFK','OFF','Break');
DELETE FROM interval_jobs WHERE NOT EXISTS (
 SELECT 1 FROM activity_blocks b WHERE b.id=block_id AND b.activity='UNKNOWN'
 AND b.source NOT IN ('manual','correction') AND b.end_ms>b.start_ms);
INSERT OR IGNORE INTO interval_jobs(block_id)
 SELECT id FROM activity_blocks WHERE activity='UNKNOWN'
 AND source NOT IN ('manual','correction') AND end_ms>start_ms;
