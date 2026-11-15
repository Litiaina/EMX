-- Native application structures, not a SQLite compatibility/translation layer.
CREATE TABLE mx_workspace.schema_meta (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK(singleton),
    revision BIGINT NOT NULL DEFAULT 1 CHECK(revision>0)
);
INSERT INTO mx_workspace.schema_meta(singleton) VALUES(TRUE);
CREATE TABLE mx_workspace.fields (
    uid TEXT PRIMARY KEY,
    module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE RESTRICT,
    key TEXT NOT NULL CHECK(key ~ '^[a-z_][a-z0-9_]{0,63}$'),
    label TEXT NOT NULL CHECK(length(btrim(label))>0),
    field_type TEXT NOT NULL CHECK(field_type IN ('text','long_text','integer','decimal','date','boolean','select','auto_number','attachments','formula','relationship','lookup','rollup')),
    required BOOLEAN NOT NULL DEFAULT FALSE,
    unique_value BOOLEAN NOT NULL DEFAULT FALSE,
    searchable BOOLEAN NOT NULL DEFAULT TRUE,
    sortable BOOLEAN NOT NULL DEFAULT TRUE,
    table_visible BOOLEAN NOT NULL DEFAULT TRUE,
    table_priority BIGINT NOT NULL DEFAULT 50,
    position BIGINT NOT NULL DEFAULT 0 CHECK(position>=0),
    active BOOLEAN NOT NULL DEFAULT TRUE,
    config JSONB NOT NULL DEFAULT '{}' CHECK(jsonb_typeof(config)='object'),
    UNIQUE(module_uid,key),
    UNIQUE(uid,module_uid)
);
CREATE INDEX origin_fields_module ON mx_workspace.fields(module_uid,active,position,uid);
-- Empty on a new installation, as in original MX. No starter business schema.
CREATE TABLE mx_workspace.system_fields (
    key TEXT PRIMARY KEY,
    label TEXT NOT NULL,
    field_type TEXT NOT NULL,
    searchable BOOLEAN NOT NULL,
    sortable BOOLEAN NOT NULL,
    table_visible BOOLEAN NOT NULL,
    table_priority BIGINT NOT NULL,
    position BIGINT NOT NULL CHECK(position>=0)
);
CREATE TABLE mx_workspace.records (
    id BIGINT GENERATED ALWAYS AS IDENTITY UNIQUE,
    uid TEXT PRIMARY KEY,
    module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE RESTRICT,
    creator_uid TEXT NOT NULL,
    revision BIGINT NOT NULL DEFAULT 1 CHECK(revision>0),
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    deleted_at BIGINT,
    deleted_by TEXT,
    UNIQUE(uid,module_uid)
);
CREATE INDEX origin_records_module ON mx_workspace.records(module_uid,deleted_at,created_at DESC,uid);
CREATE INDEX origin_records_creator ON mx_workspace.records(module_uid,creator_uid,uid);
CREATE TABLE mx_workspace.record_values (
    record_uid TEXT NOT NULL,
    field_uid TEXT NOT NULL,
    module_uid TEXT NOT NULL,
    value JSONB NOT NULL CHECK(jsonb_typeof(value) IN ('string','number','boolean','array')),
    normalized_unique TEXT,
    revision BIGINT NOT NULL CHECK(revision>0),
    updated_by TEXT NOT NULL,
    PRIMARY KEY(record_uid,field_uid),
    FOREIGN KEY(record_uid,module_uid) REFERENCES mx_workspace.records(uid,module_uid) ON DELETE CASCADE,
    FOREIGN KEY(field_uid,module_uid) REFERENCES mx_workspace.fields(uid,module_uid) ON DELETE RESTRICT
);
CREATE INDEX origin_record_values_field ON mx_workspace.record_values(field_uid,record_uid);
-- Keep revisions for cleared cells, not only cells that still have a value.
CREATE TABLE mx_workspace.record_field_revisions (
    record_uid TEXT NOT NULL REFERENCES mx_workspace.records(uid) ON DELETE CASCADE,
    field_uid TEXT NOT NULL REFERENCES mx_workspace.fields(uid) ON DELETE RESTRICT,
    revision BIGINT NOT NULL CHECK(revision>0),
    updated_by TEXT NOT NULL,
    PRIMARY KEY(record_uid,field_uid)
);
CREATE TABLE mx_workspace.record_links (
    source_uid TEXT NOT NULL REFERENCES mx_workspace.records(uid) ON DELETE CASCADE,
    field_uid TEXT NOT NULL REFERENCES mx_workspace.fields(uid) ON DELETE RESTRICT,
    target_uid TEXT NOT NULL REFERENCES mx_workspace.records(uid) ON DELETE RESTRICT,
    PRIMARY KEY(source_uid,field_uid,target_uid)
);
CREATE INDEX origin_record_links_target ON mx_workspace.record_links(target_uid,source_uid);
-- Native unique admission; no race-prone preflight-only uniqueness check.
CREATE TABLE mx_workspace.unique_values (
    field_uid TEXT NOT NULL REFERENCES mx_workspace.fields(uid) ON DELETE RESTRICT,
    normalized_value TEXT NOT NULL,
    record_uid TEXT NOT NULL REFERENCES mx_workspace.records(uid) ON DELETE CASCADE,
    PRIMARY KEY(field_uid,normalized_value),
    UNIQUE(record_uid,field_uid)
);
CREATE TABLE mx_workspace.field_sequences (
    field_uid TEXT NOT NULL REFERENCES mx_workspace.fields(uid) ON DELETE RESTRICT,
    scope_key TEXT NOT NULL,
    last_value BIGINT NOT NULL CHECK(last_value>=0),
    PRIMARY KEY(field_uid,scope_key)
);
CREATE TABLE mx_workspace.record_versions (
    uid TEXT PRIMARY KEY,
    record_uid TEXT NOT NULL REFERENCES mx_workspace.records(uid) ON DELETE RESTRICT,
    version_no BIGINT NOT NULL CHECK(version_no>0),
    revision BIGINT NOT NULL CHECK(revision>0),
    event TEXT NOT NULL,
    actor_uid TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    snapshot JSONB NOT NULL CHECK(jsonb_typeof(snapshot)='object'),
    UNIQUE(record_uid,version_no)
);
CREATE TABLE mx_workspace.client_operations (
    actor_uid TEXT NOT NULL,
    scope TEXT NOT NULL,
    operation_uid UUID NOT NULL,
    fingerprint TEXT NOT NULL CHECK(length(fingerprint)=64),
    resource_uid TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY(actor_uid,scope,operation_uid)
);
