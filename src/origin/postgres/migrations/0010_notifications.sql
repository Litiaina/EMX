-- Inbox state is shared across application instances. Work is claimed with a
-- transaction row lock, and delivery plus job progress commit together.
CREATE TABLE mx_workspace.notification_jobs (
    event_uid UUID PRIMARY KEY REFERENCES mx_workspace.events(event_uid) ON DELETE CASCADE,
    recipient_cursor TEXT NOT NULL DEFAULT '',
    created_at BIGINT NOT NULL,
    next_attempt TIMESTAMPTZ NOT NULL DEFAULT '-infinity',
    attempts BIGINT NOT NULL DEFAULT 0 CHECK(attempts>=0)
);
CREATE INDEX origin_notification_jobs_due
    ON mx_workspace.notification_jobs(next_attempt,created_at,event_uid);
CREATE TABLE mx_workspace.notification_state (
    recipient_uid TEXT PRIMARY KEY REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    last_created_at BIGINT NOT NULL DEFAULT 0,
    through_created_at BIGINT NOT NULL DEFAULT -1,
    read_at BIGINT
);
CREATE TABLE mx_workspace.notifications (
    uid TEXT PRIMARY KEY,
    recipient_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    source_event UUID NOT NULL REFERENCES mx_workspace.events(event_uid)
        ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    actor_uid TEXT,
    target_type TEXT,
    target_uid TEXT,
    module_uid TEXT,
    data JSONB NOT NULL CHECK(jsonb_typeof(data)='object'),
    dedup_key TEXT,
    created_at BIGINT NOT NULL,
    read_at BIGINT,
    UNIQUE(recipient_uid,source_event)
);
CREATE UNIQUE INDEX origin_notification_dedup
    ON mx_workspace.notifications(recipient_uid,dedup_key) WHERE dedup_key IS NOT NULL;
CREATE INDEX origin_notification_inbox
    ON mx_workspace.notifications(recipient_uid,created_at DESC,uid DESC);
CREATE INDEX origin_notification_unread
    ON mx_workspace.notifications(recipient_uid,created_at DESC,uid DESC) WHERE read_at IS NULL;

CREATE FUNCTION mx_workspace.queue_notification_event() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.kind IN ('notification.queued','record.created','record.updated','record.restored','record.deleted') THEN
        INSERT INTO mx_workspace.notification_jobs(event_uid,created_at) VALUES(NEW.event_uid,NEW.created_at);
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER origin_notification_event AFTER INSERT ON mx_workspace.events
FOR EACH ROW EXECUTE FUNCTION mx_workspace.queue_notification_event();
-- Upgrade existing development data without silently discarding pending work.
INSERT INTO mx_workspace.notification_jobs(event_uid,created_at)
SELECT event_uid,created_at FROM mx_workspace.events
WHERE kind IN ('notification.queued','record.created','record.updated','record.restored','record.deleted');
