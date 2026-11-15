CREATE TABLE mx_workspace.modules (
    uid TEXT PRIMARY KEY,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    singular_name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    icon TEXT NOT NULL DEFAULT 'file-text',
    color TEXT NOT NULL DEFAULT '#1d4ed8',
    position BIGINT NOT NULL DEFAULT 0,
    active BOOLEAN NOT NULL DEFAULT TRUE,
    config JSONB NOT NULL DEFAULT '{}' CHECK(jsonb_typeof(config)='object'),
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL
);
CREATE UNIQUE INDEX origin_modules_slug ON mx_workspace.modules(lower(slug COLLATE "C"));
CREATE TABLE mx_workspace.module_permissions (
    module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE CASCADE,
    access_level BIGINT NOT NULL CHECK(access_level BETWEEN 0 AND 3),
    can_read BOOLEAN NOT NULL DEFAULT FALSE,
    can_create BOOLEAN NOT NULL DEFAULT FALSE,
    can_update BOOLEAN NOT NULL DEFAULT FALSE,
    can_delete BOOLEAN NOT NULL DEFAULT FALSE,
    can_configure BOOLEAN NOT NULL DEFAULT FALSE,
    can_report BOOLEAN NOT NULL DEFAULT FALSE,
    can_attachments BOOLEAN NOT NULL DEFAULT FALSE,
    PRIMARY KEY(module_uid,access_level)
);
CREATE TABLE mx_workspace.module_account_permissions (
    module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE CASCADE,
    user_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    can_read BOOLEAN NOT NULL DEFAULT FALSE,
    can_create BOOLEAN NOT NULL DEFAULT FALSE,
    can_update BOOLEAN NOT NULL DEFAULT FALSE,
    can_delete BOOLEAN NOT NULL DEFAULT FALSE,
    can_configure BOOLEAN NOT NULL DEFAULT FALSE,
    can_report BOOLEAN NOT NULL DEFAULT FALSE,
    can_attachments BOOLEAN NOT NULL DEFAULT FALSE,
    updated_by TEXT,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY(module_uid,user_uid)
);
CREATE INDEX origin_module_grants_user ON mx_workspace.module_account_permissions(user_uid,module_uid);
CREATE TABLE mx_workspace.module_access_revisions (
    user_uid TEXT PRIMARY KEY REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    revision BIGINT NOT NULL DEFAULT 0 CHECK(revision>=0)
);
-- Pending shared delivery authority; an unimplemented consumer is not a live
-- broadcast guarantee. Publication is atomic with the originating mutation.
CREATE TABLE mx_workspace.events (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    event_uid UUID NOT NULL UNIQUE,
    recipient_uid TEXT REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    actor_uid TEXT,
    kind TEXT NOT NULL,
    payload JSONB NOT NULL CHECK(jsonb_typeof(payload)='object'),
    created_at BIGINT NOT NULL
);
