-- Business writers enqueue without acquiring the publication clock. A bounded
-- publisher assigns commit-ordered delivery positions only after commit.
CREATE TABLE mx_workspace.live_pending (
    event_id BIGINT PRIMARY KEY REFERENCES mx_workspace.events(id) ON DELETE CASCADE
);
INSERT INTO mx_workspace.live_pending SELECT id FROM mx_workspace.events;
CREATE FUNCTION mx_workspace.queue_live_event() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO mx_workspace.live_pending VALUES(NEW.id);
    PERFORM pg_notify('mx_origin_live_pending','');
    RETURN NEW;
END $$;
CREATE TRIGGER origin_live_event AFTER INSERT ON mx_workspace.events
FOR EACH ROW EXECUTE FUNCTION mx_workspace.queue_live_event();
CREATE TABLE mx_workspace.live_clock (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK(singleton),
    sequence BIGINT NOT NULL DEFAULT 0 CHECK(sequence>=0)
);
INSERT INTO mx_workspace.live_clock(singleton) VALUES(TRUE);
CREATE TABLE mx_workspace.live_publications (
    sequence BIGINT PRIMARY KEY CHECK(sequence>0),
    event_id BIGINT NOT NULL UNIQUE REFERENCES mx_workspace.events(id) ON DELETE CASCADE,
    recipient_uid TEXT
);
CREATE INDEX origin_live_public ON mx_workspace.live_publications(sequence) WHERE recipient_uid IS NULL;
CREATE INDEX origin_live_private ON mx_workspace.live_publications(recipient_uid,sequence) WHERE recipient_uid IS NOT NULL;
CREATE TABLE mx_workspace.live_tickets (
    uid UUID PRIMARY KEY,
    actor_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    auth_version BIGINT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX origin_live_ticket_expiry ON mx_workspace.live_tickets(expires_at);
CREATE TABLE mx_workspace.live_connections (
    uid UUID PRIMARY KEY,
    actor_uid TEXT NOT NULL REFERENCES mx_workspace.users(uid) ON DELETE CASCADE,
    auth_version BIGINT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX origin_live_presence ON mx_workspace.live_connections(expires_at,actor_uid);
CREATE INDEX origin_users_role ON mx_workspace.users(access_level,uid);
CREATE FUNCTION mx_workspace.live_authority_changed() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO mx_workspace.events(event_uid,kind,payload,created_at)
    VALUES(gen_random_uuid(),'presence.changed','{}',floor(extract(epoch FROM clock_timestamp())*1000)::bigint);
    RETURN NULL;
END $$;
CREATE TRIGGER origin_live_authority AFTER UPDATE OF name,email,access_level,auth_version OR DELETE ON mx_workspace.users
FOR EACH ROW EXECUTE FUNCTION mx_workspace.live_authority_changed();
