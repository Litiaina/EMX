ALTER TABLE mx_workspace.call_rooms DROP CONSTRAINT call_rooms_mode_check;
ALTER TABLE mx_workspace.call_rooms ADD CONSTRAINT call_rooms_mode_check
    CHECK (mode IN ('voice','video','seminar'));
ALTER TABLE mx_workspace.call_rooms ADD COLUMN presenter_uid TEXT;
ALTER TABLE mx_workspace.call_rooms ADD CONSTRAINT origin_seminar_presenter
    CHECK ((mode='seminar')=(presenter_uid IS NOT NULL));
ALTER TABLE mx_workspace.call_participants ADD COLUMN seminar_room_uid UUID;
ALTER TABLE mx_workspace.call_participants ADD COLUMN seminar_peer_uid UUID UNIQUE;
ALTER TABLE mx_workspace.call_participants ADD COLUMN seminar_seat INTEGER;
ALTER TABLE mx_workspace.call_participants ADD CONSTRAINT origin_seminar_identity
    CHECK ((seminar_room_uid IS NULL)=(seminar_peer_uid IS NULL)
        AND (seminar_room_uid IS NULL)=(seminar_seat IS NULL)
        AND (seminar_seat IS NULL OR seminar_seat BETWEEN 1 AND 100));
ALTER TABLE mx_workspace.call_participants ADD CONSTRAINT origin_seminar_seat
    UNIQUE(seminar_room_uid,seminar_seat);

-- A media disconnect must survive the instance that removed the session.
CREATE TABLE mx_workspace.seminar_disconnects (
    room_uid UUID NOT NULL,
    peer_uid UUID NOT NULL,
    retry_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(room_uid,peer_uid)
);
CREATE INDEX origin_seminar_disconnect_due ON mx_workspace.seminar_disconnects(retry_at);
CREATE FUNCTION mx_workspace.queue_seminar_disconnect() RETURNS TRIGGER
LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.seminar_room_uid IS NOT NULL AND
        (TG_OP='DELETE' OR NEW.seminar_peer_uid IS DISTINCT FROM OLD.seminar_peer_uid) THEN
        INSERT INTO mx_workspace.seminar_disconnects(room_uid,peer_uid)
        VALUES(OLD.seminar_room_uid,OLD.seminar_peer_uid)
        ON CONFLICT DO NOTHING;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER origin_seminar_disconnect
AFTER DELETE OR UPDATE OF seminar_peer_uid ON mx_workspace.call_participants
FOR EACH ROW EXECUTE FUNCTION mx_workspace.queue_seminar_disconnect();
