-- A decision owns an exact immutable snapshot and configuration revision.
ALTER TABLE mx_workspace.record_versions ADD CONSTRAINT origin_version_record_revision
    UNIQUE(uid,record_uid,revision);
CREATE TRIGGER origin_record_versions_immutable BEFORE UPDATE OR DELETE ON mx_workspace.record_versions
FOR EACH ROW EXECUTE FUNCTION mx_workspace.immutable_configuration_history();
CREATE TABLE mx_workspace.workflow_instances (
    record_uid TEXT PRIMARY KEY,
    module_uid TEXT NOT NULL,
    state TEXT NOT NULL,
    revision BIGINT NOT NULL CHECK(revision>0),
    record_revision BIGINT NOT NULL CHECK(record_revision>0),
    configuration_revision BIGINT NOT NULL,
    FOREIGN KEY(record_uid,module_uid) REFERENCES mx_workspace.records(uid,module_uid) ON DELETE RESTRICT,
    FOREIGN KEY(module_uid,configuration_revision) REFERENCES mx_workspace.workflow_config_history(module_uid,revision) ON DELETE RESTRICT
);
CREATE INDEX origin_workflow_instances_state ON mx_workspace.workflow_instances(state,record_uid);
CREATE INDEX origin_records_workflow_queue ON mx_workspace.records(module_uid,uid) WHERE deleted_at IS NULL;
CREATE TABLE mx_workspace.workflow_events (
    uid TEXT PRIMARY KEY,
    record_uid TEXT NOT NULL,
    module_uid TEXT NOT NULL,
    sequence BIGINT NOT NULL CHECK(sequence>0),
    configuration_revision BIGINT NOT NULL,
    action_key TEXT NOT NULL,
    action_name TEXT NOT NULL,
    from_state TEXT NOT NULL,
    from_name TEXT NOT NULL,
    to_state TEXT NOT NULL,
    to_name TEXT NOT NULL,
    actor_uid TEXT NOT NULL,
    note TEXT NOT NULL CHECK(length(note)<=2000),
    record_revision BIGINT NOT NULL,
    snapshot_uid TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    UNIQUE(record_uid,sequence),
    FOREIGN KEY(record_uid,module_uid) REFERENCES mx_workspace.records(uid,module_uid) ON DELETE RESTRICT,
    FOREIGN KEY(module_uid,configuration_revision) REFERENCES mx_workspace.workflow_config_history(module_uid,revision) ON DELETE RESTRICT,
    FOREIGN KEY(snapshot_uid,record_uid,record_revision) REFERENCES mx_workspace.record_versions(uid,record_uid,revision) ON DELETE RESTRICT
);
CREATE TRIGGER origin_workflow_events_immutable BEFORE UPDATE OR DELETE ON mx_workspace.workflow_events
FOR EACH ROW EXECUTE FUNCTION mx_workspace.immutable_configuration_history();
