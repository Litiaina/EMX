CREATE TABLE mx_workspace.module_notification_policy (
    module_uid TEXT PRIMARY KEY REFERENCES mx_workspace.modules(uid) ON DELETE CASCADE,
    revision BIGINT NOT NULL CHECK(revision>0),
    policy JSONB NOT NULL CHECK(jsonb_typeof(policy)='object')
);

CREATE TABLE mx_workspace.record_assignments (
    record_uid TEXT PRIMARY KEY REFERENCES mx_workspace.records(uid) ON DELETE CASCADE,
    assignee_uid TEXT REFERENCES mx_workspace.users(uid) ON DELETE SET NULL,
    revision BIGINT NOT NULL CHECK(revision>0)
);

CREATE TABLE mx_workspace.record_replies (
    uid UUID PRIMARY KEY,
    record_uid TEXT NOT NULL REFERENCES mx_workspace.records(uid) ON DELETE CASCADE,
    sequence BIGINT GENERATED ALWAYS AS IDENTITY,
    author_uid TEXT NOT NULL,
    parent_uid UUID,
    mention_uid TEXT,
    body TEXT NOT NULL CHECK(length(body) BETWEEN 1 AND 4000),
    created_at BIGINT NOT NULL,
    UNIQUE(record_uid,uid),
    FOREIGN KEY(record_uid,parent_uid) REFERENCES mx_workspace.record_replies(record_uid,uid) DEFERRABLE INITIALLY DEFERRED
);
CREATE UNIQUE INDEX origin_record_replies_page ON mx_workspace.record_replies(record_uid,sequence DESC);

-- Keep general activity in the live record feed. Retire outstanding work for
-- the previous broadcast behavior without deleting published inbox history.
CREATE OR REPLACE FUNCTION mx_workspace.queue_notification_event() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.kind IN ('notification.queued','message.notice','file.notice') THEN
        INSERT INTO mx_workspace.notification_jobs(event_uid,created_at) VALUES(NEW.event_uid,NEW.created_at);
    END IF;
    RETURN NEW;
END $$;
DELETE FROM mx_workspace.notification_jobs j USING mx_workspace.events e
WHERE j.event_uid=e.event_uid
  AND e.kind IN ('record.created','record.updated','record.restored','record.deleted','attachment.created');
