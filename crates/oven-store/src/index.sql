CREATE TABLE sources(id INTEGER PRIMARY KEY, kind TEXT NOT NULL, name TEXT NOT NULL, stamp TEXT NOT NULL,
    UNIQUE(kind,name));
CREATE TABLE sessions(source INTEGER PRIMARY KEY REFERENCES sources ON DELETE CASCADE,
    root TEXT NOT NULL, title TEXT, preview TEXT NOT NULL, modified_ns INTEGER NOT NULL);
CREATE INDEX sessions_by_root ON sessions(root,modified_ns DESC);
CREATE TABLE trace_runs(source INTEGER REFERENCES sources ON DELETE CASCADE,
    run TEXT, started INTEGER NOT NULL, bytes INTEGER NOT NULL, PRIMARY KEY(source,run)) WITHOUT ROWID;
CREATE TABLE usage_events(source INTEGER REFERENCES sources ON DELETE CASCADE, at INTEGER NOT NULL,
    model TEXT NOT NULL, input INTEGER NOT NULL, output INTEGER NOT NULL, cached INTEGER);
CREATE INDEX usage_source ON usage_events(source);
