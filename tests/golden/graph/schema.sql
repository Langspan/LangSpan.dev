user_version = 7

-- index baselines_by_path on baselines
CREATE INDEX baselines_by_path ON baselines(workspace_id, path);

-- index files_by_content on files
CREATE INDEX files_by_content ON files(content, workspace_id);

-- index imports_by_path on imports
CREATE INDEX imports_by_path ON imports(workspace_id, path);

-- index inflight_by_path on inflight
CREATE INDEX inflight_by_path ON inflight(workspace_id, path);

-- index mentions_by_content on mentions
CREATE INDEX mentions_by_content ON mentions(content, calls);

-- index symbols_by_name on symbols
CREATE INDEX symbols_by_name ON symbols(workspace_id, name);

-- index symbols_by_path on symbols
CREATE INDEX symbols_by_path ON symbols(workspace_id, path);

-- table baselines on baselines
CREATE TABLE baselines (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
    kind TEXT NOT NULL, signature TEXT NOT NULL, block_digest TEXT,
    line INTEGER NOT NULL, end_line INTEGER NOT NULL);

-- table contents on contents
CREATE TABLE contents (id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE);

-- table files on files
CREATE TABLE files (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL,
    scan_digest TEXT NOT NULL, digest TEXT, partial INTEGER NOT NULL DEFAULT 0,
    baseline_digest TEXT, partial_since INTEGER, oversize_digest TEXT, dirty INTEGER,
    content INTEGER, PRIMARY KEY (workspace_id, path)) WITHOUT ROWID;

-- table imports on imports
CREATE TABLE imports (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL, target TEXT NOT NULL,
    line INTEGER NOT NULL);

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
    name TEXT NOT NULL, content INTEGER NOT NULL, lines TEXT NOT NULL, calls TEXT NOT NULL,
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
    workspace_id TEXT NOT NULL PRIMARY KEY, too_large INTEGER NOT NULL,
    unscanned INTEGER NOT NULL, languages TEXT NOT NULL) WITHOUT ROWID;

-- table symbols on symbols
CREATE TABLE symbols (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
    kind TEXT NOT NULL, line INTEGER NOT NULL, end_line INTEGER NOT NULL,
    signature TEXT NOT NULL, exported INTEGER NOT NULL, body_digest TEXT NOT NULL);

-- table unread on unread
CREATE TABLE unread (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL, reason TEXT NOT NULL,
    PRIMARY KEY (workspace_id, path)) WITHOUT ROWID;

-- trigger content_left on files
CREATE TRIGGER content_left AFTER DELETE ON files
WHEN NOT EXISTS (SELECT 1 FROM files WHERE content = old.content) BEGIN
    DELETE FROM mentions WHERE content = old.content;
    DELETE FROM contents WHERE id = old.content;
END;

-- trigger content_replaced on files
CREATE TRIGGER content_replaced AFTER UPDATE OF content ON files
WHEN NOT EXISTS (SELECT 1 FROM files WHERE content = old.content) BEGIN
    DELETE FROM mentions WHERE content = old.content;
    DELETE FROM contents WHERE id = old.content;
END;

-- view called on called
CREATE VIEW called AS
    SELECT f.workspace_id, f.path, m.name AS callee, c.value AS line
    FROM files f CROSS JOIN mentions m ON m.content = f.content CROSS JOIN json_each(m.calls) c
    WHERE m.calls != '[]';

-- view mentioned on mentioned
CREATE VIEW mentioned AS
    SELECT f.workspace_id, f.path, f.digest, m.name, m.lines
    FROM mentions m CROSS JOIN files f INDEXED BY files_by_content ON f.content = m.content
    WHERE m.lines != '[]';
