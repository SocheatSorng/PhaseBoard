-- PhaseBoard schema v2 (phase 3): an edit counter on every editable row. An edit form carries
-- the version it was opened at; a save whose version is no longer current is refused, so an
-- edit never overwrites a change made meanwhile. `updated_at` cannot do this: two writes can
-- fall in the same millisecond. Never edit this file once released.

ALTER TABLE project ADD COLUMN version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1);
ALTER TABLE milestone ADD COLUMN version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1);
ALTER TABLE task ADD COLUMN version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1);
