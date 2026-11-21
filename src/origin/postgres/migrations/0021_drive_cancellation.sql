-- Native cancellation is durable work. Business cancellation does not release
-- an object's allocation budget until its exact owner acknowledges removal.
CREATE TABLE mx_workspace.drive_cancel_jobs (
 native_operation UUID PRIMARY KEY REFERENCES mx_workspace.drive_uploads(native_operation) ON DELETE RESTRICT,
 lease_owner UUID,lease_until TIMESTAMPTZ,fence BIGINT NOT NULL DEFAULT 0,
 attempts BIGINT NOT NULL DEFAULT 0,next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
 CHECK((lease_owner IS NULL)=(lease_until IS NULL))
);
CREATE OR REPLACE FUNCTION mx_origin.guard_object() RETURNS TRIGGER LANGUAGE plpgsql AS $$
DECLARE count_parts BIGINT;
BEGIN
 IF ROW(NEW.uid,NEW.operation_uid,NEW.logical_key,NEW.total_bytes,NEW.content_type,NEW.node_uid,NEW.pool_id,NEW.generation)
  IS DISTINCT FROM ROW(OLD.uid,OLD.operation_uid,OLD.logical_key,OLD.total_bytes,OLD.content_type,OLD.node_uid,OLD.pool_id,OLD.generation) THEN
  RAISE EXCEPTION 'Origin object identity and placement are immutable' USING ERRCODE='23514';
 END IF;
 IF OLD.link_key IS NOT NULL AND ROW(NEW.link_key,NEW.part_bytes) IS DISTINCT FROM ROW(OLD.link_key,OLD.part_bytes) THEN
  RAISE EXCEPTION 'Origin LINK allocation is immutable' USING ERRCODE='23514';
 END IF;
 IF NEW.state<>OLD.state AND NOT (
  (OLD.state='reserved' AND NEW.state IN ('allocating','abandoned')) OR
  (OLD.state='allocating' AND NEW.state='allocated') OR
  (OLD.state='allocated' AND NEW.state IN ('ready','purged')) OR
  (OLD.state='ready' AND NEW.state='retiring') OR (OLD.state='retiring' AND NEW.state='purged')) THEN
  RAISE EXCEPTION 'Invalid Origin object lifecycle transition' USING ERRCODE='23514';
 END IF;
 IF NEW.state='ready' AND OLD.state<>'ready' THEN
  SELECT count(*) INTO count_parts FROM mx_origin.part_receipts WHERE object_uid=NEW.uid;
  IF count_parts<>NEW.total_bytes/NEW.part_bytes+(NEW.total_bytes%NEW.part_bytes>0)::INTEGER THEN
   RAISE EXCEPTION 'Origin object has unconfirmed parts' USING ERRCODE='23514';
  END IF;
 END IF;
 IF NEW.state<>OLD.state AND NEW.state IN ('retiring','purged') AND (
  EXISTS(SELECT FROM mx_origin.object_references WHERE object_uid=NEW.uid) OR
  EXISTS(SELECT FROM mx_origin.retention_pins WHERE object_uid=NEW.uid)) THEN
  RAISE EXCEPTION 'Origin object still has retained references or pins' USING ERRCODE='23514';
 END IF;
 IF OLD.state='allocated' AND NEW.state='purged' AND NOT EXISTS(
  SELECT FROM mx_workspace.drive_cancel_jobs j JOIN mx_workspace.drive_uploads u ON u.native_operation=j.native_operation
  WHERE u.native_operation=OLD.operation_uid AND u.cancelled AND NOT u.completed
 ) THEN RAISE EXCEPTION 'Cancelled allocation lacks durable business authority' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END $$;
CREATE OR REPLACE FUNCTION mx_origin.object_transition() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
 IF OLD.state='allocated' AND NEW.state='ready' THEN
  UPDATE mx_origin.storage_pools SET reserved_bytes=reserved_bytes-NEW.total_bytes,committed_bytes=committed_bytes+NEW.total_bytes
   WHERE node_uid=NEW.node_uid AND pool_id=NEW.pool_id AND generation=NEW.generation;
 ELSIF (OLD.state='reserved' AND NEW.state='abandoned') OR (OLD.state='allocated' AND NEW.state='purged') THEN
  UPDATE mx_origin.storage_pools SET reserved_bytes=reserved_bytes-NEW.total_bytes
   WHERE node_uid=NEW.node_uid AND pool_id=NEW.pool_id AND generation=NEW.generation;
 ELSIF OLD.state='ready' AND NEW.state='retiring' THEN
  INSERT INTO mx_origin.purge_jobs(object_uid) VALUES(NEW.uid);
 ELSIF OLD.state='retiring' AND NEW.state='purged' THEN
  UPDATE mx_origin.storage_pools SET committed_bytes=committed_bytes-NEW.total_bytes
   WHERE node_uid=NEW.node_uid AND pool_id=NEW.pool_id AND generation=NEW.generation;
  DELETE FROM mx_origin.purge_jobs WHERE object_uid=NEW.uid;
 END IF;
 RETURN NULL;
END $$;
