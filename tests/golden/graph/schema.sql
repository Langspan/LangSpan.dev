user_version = 17

-- index files_by_baseline on files
CREATE INDEX files_by_baseline ON files(baseline) WHERE baseline IS NOT content;

-- index files_by_content on files
CREATE INDEX files_by_content ON files(content, workspace_id);

-- index files_changed on files
CREATE INDEX files_changed ON files(workspace_id, path) WHERE dirty;

-- index inflight_by_path on inflight
CREATE INDEX inflight_by_path ON inflight(workspace_id, path);

-- index mentions_by_content on mentions
CREATE INDEX mentions_by_content ON mentions(content);

-- index symbols_by_content on symbols
CREATE INDEX symbols_by_content ON symbols(content);

-- table contents on contents
CREATE TABLE contents (
    id INTEGER PRIMARY KEY, project INTEGER NOT NULL, key TEXT NOT NULL,
    partial INTEGER NOT NULL, sha256 TEXT NOT NULL, UNIQUE (project, key));

-- table files on files
CREATE TABLE files (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL,
    scan_digest TEXT NOT NULL, digest TEXT, partial INTEGER NOT NULL DEFAULT 0,
    oversize_digest TEXT, dirty INTEGER,
    content INTEGER, baseline INTEGER,
    behind INTEGER AS (digest IS NOT scan_digest), blind INTEGER AS (partial OR digest IS NOT scan_digest),
    PRIMARY KEY (workspace_id, path)) WITHOUT ROWID;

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
    name TEXT NOT NULL, project INTEGER NOT NULL, content INTEGER NOT NULL,
    lines TEXT NOT NULL, PRIMARY KEY (name, project, content)) WITHOUT ROWID;

-- table passes on passes
CREATE TABLE passes (
    workspace_id TEXT NOT NULL PRIMARY KEY, count INTEGER NOT NULL) WITHOUT ROWID;

-- table projects on projects
CREATE TABLE projects (id INTEGER PRIMARY KEY, common_dir TEXT NOT NULL UNIQUE);

-- table retries on retries
CREATE TABLE retries (
    workspace_id TEXT NOT NULL, path TEXT NOT NULL, stage TEXT NOT NULL,
    version TEXT NOT NULL, failures INTEGER NOT NULL, next_pass INTEGER NOT NULL,
    PRIMARY KEY (workspace_id, path, stage)) WITHOUT ROWID;

-- table roots on roots
CREATE TABLE roots (
    workspace_id TEXT NOT NULL PRIMARY KEY, root TEXT NOT NULL,
    revision INTEGER NOT NULL, project INTEGER NOT NULL) WITHOUT ROWID;

-- table scan_summary on scan_summary
CREATE TABLE scan_summary (
    workspace_id TEXT NOT NULL PRIMARY KEY, unread INTEGER NOT NULL,
    changed INTEGER NOT NULL) WITHOUT ROWID;

-- table symbols on symbols
CREATE TABLE symbols (
    name TEXT NOT NULL, project INTEGER NOT NULL, content INTEGER NOT NULL,
    place INTEGER NOT NULL,
    kind TEXT NOT NULL, line INTEGER NOT NULL, end_line INTEGER NOT NULL,
    signature TEXT NOT NULL, exported INTEGER NOT NULL, body_digest TEXT NOT NULL,
    block_digest TEXT, PRIMARY KEY (name, project, content, place)) WITHOUT ROWID;

-- table totals on totals
CREATE TABLE totals (
    workspace_id TEXT NOT NULL PRIMARY KEY, files INTEGER NOT NULL DEFAULT 0,
    behind INTEGER NOT NULL DEFAULT 0, partial INTEGER NOT NULL DEFAULT 0,
    blind INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;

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

-- trigger file_added on files
CREATE TRIGGER file_added AFTER INSERT ON files BEGIN
    INSERT INTO totals(workspace_id) VALUES (new.workspace_id) ON CONFLICT DO NOTHING;
    UPDATE totals SET files = files + 1, behind = behind + new.behind,
        partial = partial + new.partial, blind = blind + new.blind
    WHERE workspace_id = new.workspace_id;
END;

-- trigger file_changed on files
CREATE TRIGGER file_changed AFTER UPDATE OF digest, scan_digest, partial ON files BEGIN
    UPDATE totals SET behind = behind + new.behind - old.behind,
        partial = partial + new.partial - old.partial, blind = blind + new.blind - old.blind
    WHERE workspace_id = new.workspace_id;
END;

-- trigger file_removed on files
CREATE TRIGGER file_removed AFTER DELETE ON files BEGIN
    UPDATE totals SET files = files - 1, behind = behind - old.behind,
        partial = partial - old.partial, blind = blind - old.blind
    WHERE workspace_id = old.workspace_id;
END;

-- view defined on defined
CREATE VIEW defined AS
    SELECT r.workspace_id, f.path, s.*
    FROM roots r CROSS JOIN symbols s USING (project)
    CROSS JOIN files f INDEXED BY files_by_content
    ON f.content = s.content AND f.workspace_id = r.workspace_id;

-- view mentioned on mentioned
CREATE VIEW mentioned AS
    SELECT r.workspace_id, f.path, m.content, m.name, m.lines
    FROM roots r CROSS JOIN mentions m USING (project)
    CROSS JOIN files f INDEXED BY files_by_content
    ON f.content = m.content AND f.workspace_id = r.workspace_id;
