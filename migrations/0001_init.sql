-- PhaseBoard schema v1. Never edit this file once released: add a new migration instead.

CREATE TABLE project (
    id               INTEGER PRIMARY KEY,
    key              TEXT    NOT NULL UNIQUE,
    name             TEXT    NOT NULL,
    description      TEXT    NOT NULL DEFAULT '',
    next_task_number INTEGER NOT NULL DEFAULT 1 CHECK (next_task_number >= 1),
    archived         INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
    created_at       TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at       TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE TABLE stage (
    id         INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES project (id),
    name       TEXT    NOT NULL COLLATE NOCASE,
    position   INTEGER NOT NULL,
    is_done    INTEGER NOT NULL DEFAULT 0 CHECK (is_done IN (0, 1)),
    UNIQUE (project_id, name),
    UNIQUE (id, project_id)
) STRICT;

CREATE TABLE milestone (
    id          INTEGER PRIMARY KEY,
    project_id  INTEGER NOT NULL REFERENCES project (id),
    name        TEXT    NOT NULL,
    description TEXT    NOT NULL DEFAULT '',
    due_date    TEXT,
    position    INTEGER NOT NULL,
    archived    INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
    created_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (id, project_id)
) STRICT;

-- The composite foreign keys make it impossible for a task to point at another project's
-- stage or milestone, whatever the code above does.
CREATE TABLE task (
    id           INTEGER PRIMARY KEY,
    project_id   INTEGER NOT NULL REFERENCES project (id),
    number       INTEGER NOT NULL CHECK (number >= 1),
    title        TEXT    NOT NULL,
    description  TEXT    NOT NULL DEFAULT '',
    stage_id     INTEGER NOT NULL,
    milestone_id INTEGER,
    priority     TEXT    NOT NULL DEFAULT 'none'
                 CHECK (priority IN ('none', 'low', 'medium', 'high', 'urgent')),
    due_date     TEXT,
    position     INTEGER NOT NULL,
    archived     INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
    created_at   TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at   TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (project_id, number),
    FOREIGN KEY (stage_id, project_id) REFERENCES stage (id, project_id),
    FOREIGN KEY (milestone_id, project_id) REFERENCES milestone (id, project_id)
) STRICT;

CREATE INDEX task_board ON task (project_id, stage_id, position);

CREATE TABLE tag (
    id         INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES project (id),
    name       TEXT    NOT NULL COLLATE NOCASE,
    UNIQUE (project_id, name)
) STRICT;

CREATE TABLE task_tag (
    task_id INTEGER NOT NULL REFERENCES task (id),
    tag_id  INTEGER NOT NULL REFERENCES tag (id),
    PRIMARY KEY (task_id, tag_id)
) STRICT;

-- One row per change, written in the same transaction as the change.
CREATE TABLE activity (
    id           INTEGER PRIMARY KEY,
    project_id   INTEGER NOT NULL REFERENCES project (id),
    milestone_id INTEGER REFERENCES milestone (id),
    task_id      INTEGER REFERENCES task (id),
    actor        TEXT    NOT NULL CHECK (actor IN ('web', 'mcp')),
    kind         TEXT    NOT NULL,
    detail       TEXT    NOT NULL DEFAULT '{}' CHECK (json_valid(detail)),
    at           TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE INDEX activity_task ON activity (task_id, id);
CREATE INDEX activity_project ON activity (project_id, id);
