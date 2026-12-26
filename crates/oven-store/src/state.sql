CREATE TABLE imported(kind TEXT, key TEXT, PRIMARY KEY(kind,key)) WITHOUT ROWID;
CREATE TABLE recent_sessions(root TEXT PRIMARY KEY, session TEXT NOT NULL);
CREATE INDEX recent_by_session ON recent_sessions(session);
CREATE TABLE memory_stats(scope TEXT, note TEXT, reads INTEGER NOT NULL DEFAULT 0,
    last_read_ms INTEGER, pinned INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(scope,note)) WITHOUT ROWID;
CREATE TABLE desktop_projects(position INTEGER PRIMARY KEY, root TEXT NOT NULL UNIQUE);
CREATE TABLE session_pins(session TEXT PRIMARY KEY);
CREATE TABLE session_plugins(session TEXT, plugin TEXT, digest TEXT NOT NULL,
    PRIMARY KEY(session,plugin)) WITHOUT ROWID;
CREATE TABLE schedules(id TEXT PRIMARY KEY, position INTEGER NOT NULL, task TEXT NOT NULL, next INTEGER);
CREATE TABLE schedule_runs(id INTEGER PRIMARY KEY, schedule TEXT NOT NULL REFERENCES schedules(id) ON DELETE CASCADE,
    started INTEGER NOT NULL, session TEXT, outcome TEXT NOT NULL, finished INTEGER);
CREATE INDEX schedule_history ON schedule_runs(schedule,id DESC);
CREATE TABLE plugin_kv(namespace TEXT, key TEXT, value TEXT NOT NULL,
    PRIMARY KEY(namespace,key)) WITHOUT ROWID;
