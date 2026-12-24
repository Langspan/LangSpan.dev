user_version = 12

-- index files_by_baseline on files
CREATE INDEX files_by_baseline ON files(baseline) WHERE baseline IS NOT content;

-- index files_by_content on files
CREATE INDEX files_by_content ON files(content, workspace_id);

-- index inflight_by_path on inflight
CREATE INDEX inflight_by_path ON inflight(workspace_id, path);

-- index mentions_by_content on mentions
CREATE INDEX mentions_by_content ON mentions(content);

-- index symbols_by_content on symbols
CREATE INDEX symbols_by_content ON symbols(content);

-- table contents on contents
CREATE TABLE contents (
    id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE, partial INTEGER NOT NULL);

-- table files on files
CREATE TABLE files (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL,
    scan_digest TEXT NOT NULL, digest TEXT, partial INTEGER NOT NULL DEFAULT 0,
    oversize_digest TEXT, dirty INTEGER,
    content INTEGER, baseline INTEGER, PRIMARY KEY (workspace_id, path)) WITHOUT ROWID;

-- table inflight on inflight
CREATE TABLE inflight (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
    kind TEXT NOT NULL, signature TEXT NOT NULL, fresh INTEGER, renamed_from TEXT);

-- table inflight_files on inflight_files
CREATE TABLE inflight_files (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL, digest TEXT NOT NULL,
    head_object TEXT, PRIMARY KEY (workspace_id, path)) WITHOUT ROWID;

-- table mentions on mentions
CREATE TABLE mentions (
    name TEXT NOT NULL, content INTEGER NOT NULL, lines TEXT NOT NULL,
    PRIMARY KEY (name, content)) WITHOUT ROWID;

-- table passes on passes
CREATE TABLE passes (
    workspace_id TEXT NOT NULL PRIMARY KEY, count INTEGER NOT NULL) WITHOUT ROWID;

-- table retries on retries
CREATE TABLE retries (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL, stage TEXT NOT NULL,
    version TEXT NOT NULL, failures INTEGER NOT NULL, next_pass INTEGER NOT NULL,
    PRIMARY KEY (workspace_id, path, stage)) WITHOUT ROWID;

-- table roots on roots
CREATE TABLE roots (
    workspace_id TEXT NOT NULL PRIMARY KEY, root TEXT NOT NULL,
    revision INTEGER NOT NULL) WITHOUT ROWID;

-- table scan_summary on scan_summary
CREATE TABLE scan_summary (
    workspace_id TEXT NOT NULL PRIMARY KEY, unread INTEGER NOT NULL) WITHOUT ROWID;

-- table symbols on symbols
CREATE TABLE symbols (
    name TEXT NOT NULL, content INTEGER NOT NULL, place INTEGER NOT NULL,
    kind TEXT NOT NULL, line INTEGER NOT NULL, end_line INTEGER NOT NULL,
    signature TEXT NOT NULL, exported INTEGER NOT NULL, body_digest TEXT NOT NULL,
    block_digest TEXT, PRIMARY KEY (name, content, place)) WITHOUT ROWID;

-- table unread on unread
CREATE TABLE unread (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL,
    PRIMARY KEY (workspace_id, path)) WITHOUT ROWID;

-- trigger content_gone on contents
CREATE TRIGGER content_gone AFTER DELETE ON contents BEGIN
    DELETE FROM mentions WHERE content = old.id;
    DELETE FROM symbols WHERE content = old.id;
END;

-- trigger content_left on files
CREATE TRIGGER content_left AFTER DELETE ON files BEGIN
    DELETE FROM contents WHERE id IN (old.content, old.baseline)
    AND NOT EXISTS (SELECT 1 FROM files WHERE content = id)
    AND NOT EXISTS (SELECT 1 FROM files WHERE baseline = id AND baseline IS NOT content);
END;

-- trigger content_replaced on files
CREATE TRIGGER content_replaced AFTER UPDATE OF content ON files BEGIN
    DELETE FROM contents WHERE id IN (old.content, old.baseline)
    AND NOT EXISTS (SELECT 1 FROM files WHERE content = id)
    AND NOT EXISTS (SELECT 1 FROM files WHERE baseline = id AND baseline IS NOT content);
END;

-- view defined on defined
CREATE VIEW defined AS
    SELECT f.workspace_id, f.path, f.digest, s.*
    FROM symbols s CROSS JOIN files f INDEXED BY files_by_content ON f.content = s.content;

-- view defined_in_files on defined_in_files
CREATE VIEW defined_in_files AS
    SELECT f.workspace_id, f.path, f.digest, s.*
    FROM files f CROSS JOIN symbols s ON s.content = f.content;

-- view mentioned on mentioned
CREATE VIEW mentioned AS
    SELECT f.workspace_id, f.path, f.digest, m.name, m.lines
    FROM mentions m CROSS JOIN files f INDEXED BY files_by_content ON f.content = m.content;
