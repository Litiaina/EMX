CREATE TABLE mx_workspace.import_jobs (
    uid UUID PRIMARY KEY,
    module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE CASCADE,
    actor_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    filename TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    sheets JSONB NOT NULL,
    config JSONB NOT NULL DEFAULT '{}',
    state TEXT NOT NULL DEFAULT 'draft' CHECK (state IN ('draft', 'ready', 'paused', 'completed')),
    created_at BIGINT NOT NULL,
    total INTEGER NOT NULL DEFAULT 0,
    imported INTEGER NOT NULL DEFAULT 0,
    failed INTEGER NOT NULL DEFAULT 0,
    CHECK (imported >= 0 AND failed >= 0 AND imported + failed <= total)
);
CREATE INDEX origin_import_owner ON mx_workspace.import_jobs (module_uid, actor_uid, created_at DESC, uid);

CREATE TABLE mx_workspace.import_rows (
    job_uid UUID NOT NULL REFERENCES mx_workspace.import_jobs(uid) ON DELETE CASCADE,
    sheet INTEGER NOT NULL,
    source_row INTEGER NOT NULL,
    cells JSONB NOT NULL,
    state TEXT NOT NULL DEFAULT 'source' CHECK (state IN ('source', 'excluded', 'pending', 'failed', 'imported')),
    mapped_values JSONB NOT NULL DEFAULT '{}',
    errors JSONB NOT NULL DEFAULT '[]',
    operation_uid UUID NOT NULL,
    record_uid TEXT,
    PRIMARY KEY (job_uid, sheet, source_row),
    CHECK ((state = 'imported') = (record_uid IS NOT NULL))
);
CREATE INDEX origin_import_state ON mx_workspace.import_rows (job_uid, state, sheet, source_row);
