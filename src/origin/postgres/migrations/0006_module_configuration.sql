-- Optional presentation/process settings retain their original public contracts.
-- Nothing is configured automatically on a blank installation.
CREATE TABLE mx_workspace.module_workspaces (
    module_uid TEXT PRIMARY KEY REFERENCES mx_workspace.modules(uid) ON DELETE CASCADE,
    revision BIGINT NOT NULL CHECK(revision>0),
    layout JSONB NOT NULL CHECK(jsonb_typeof(layout)='object')
);
CREATE TABLE mx_workspace.workspace_history (
    module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE RESTRICT,
    revision BIGINT NOT NULL CHECK(revision>0),
    layout JSONB NOT NULL CHECK(jsonb_typeof(layout)='object'),
    actor_uid TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY(module_uid,revision)
);
CREATE TABLE mx_workspace.workflows (
    module_uid TEXT PRIMARY KEY REFERENCES mx_workspace.modules(uid) ON DELETE CASCADE,
    revision BIGINT NOT NULL CHECK(revision>0),
    definition JSONB NOT NULL CHECK(jsonb_typeof(definition)='object')
);
CREATE TABLE mx_workspace.workflow_config_history (
    module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE RESTRICT,
    revision BIGINT NOT NULL CHECK(revision>0),
    definition JSONB NOT NULL CHECK(jsonb_typeof(definition)='object'),
    actor_uid TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY(module_uid,revision)
);
-- Settings authority is distinct from the operational books, ported separately.
CREATE TABLE mx_workspace.books (
    module_uid TEXT PRIMARY KEY REFERENCES mx_workspace.modules(uid) ON DELETE CASCADE,
    revision BIGINT NOT NULL CHECK(revision>0),
    settings JSONB NOT NULL CHECK(jsonb_typeof(settings)='object')
);
-- Historical configuration is evidence, never mutable through runtime DML.
CREATE FUNCTION mx_workspace.immutable_configuration_history() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION USING ERRCODE='23514', MESSAGE='Configuration history is immutable';
END
$$;
CREATE TRIGGER origin_workspace_history_immutable BEFORE UPDATE OR DELETE ON mx_workspace.workspace_history
FOR EACH ROW EXECUTE FUNCTION mx_workspace.immutable_configuration_history();
CREATE TRIGGER origin_workflow_history_immutable BEFORE UPDATE OR DELETE ON mx_workspace.workflow_config_history
FOR EACH ROW EXECUTE FUNCTION mx_workspace.immutable_configuration_history();
