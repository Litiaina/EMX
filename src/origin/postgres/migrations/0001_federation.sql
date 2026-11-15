-- Origin-owned metadata only. N1 owns pool layout and all object bytes.
CREATE SCHEMA mx_origin;
CREATE TABLE mx_origin.identity (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK(singleton),
    product TEXT NOT NULL CHECK(product='litiaina-mx-origin')
);
INSERT INTO mx_origin.identity(product) VALUES('litiaina-mx-origin');
CREATE TABLE mx_origin.migrations (
    version BIGINT PRIMARY KEY, sha256 TEXT NOT NULL CHECK(sha256 ~ '^[0-9a-f]{64}$'),
    applied_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
CREATE TABLE mx_origin.storage_nodes (
    uid UUID PRIMARY KEY, endpoint TEXT NOT NULL UNIQUE,
    fragment TEXT NOT NULL, credential_ref TEXT NOT NULL, ca_ref TEXT,
    state TEXT NOT NULL DEFAULT 'draining' CHECK(state IN ('active','draining','read_only','offline')),
    revision BIGINT NOT NULL DEFAULT 1 CHECK(revision>0)
);
CREATE TABLE mx_origin.storage_pools (
    node_uid UUID NOT NULL REFERENCES mx_origin.storage_nodes(uid) ON DELETE RESTRICT,
    pool_id TEXT NOT NULL CHECK(pool_id ~ '^[0-9a-f]{32}$'),
    generation BIGINT NOT NULL CHECK(generation>0),
    data_shards INTEGER NOT NULL CHECK(data_shards>0 AND data_shards<=65535),
    parity_shards INTEGER NOT NULL CHECK(parity_shards>=0 AND parity_shards<=65535),
    block_bytes BIGINT NOT NULL CHECK(block_bytes>0 AND block_bytes<=4294967295),
    sealed BOOLEAN NOT NULL,
    verified_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    -- Operator allocation budget, NOT a claim about physical disk free space.
    capacity_bytes BIGINT NOT NULL CHECK(capacity_bytes>0),
    reserved_bytes BIGINT NOT NULL DEFAULT 0 CHECK(reserved_bytes>=0),
    committed_bytes BIGINT NOT NULL DEFAULT 0 CHECK(committed_bytes>=0),
    PRIMARY KEY(node_uid,pool_id,generation), UNIQUE(pool_id,generation),
    CHECK(committed_bytes<=capacity_bytes AND reserved_bytes<=capacity_bytes-committed_bytes)
);
CREATE TABLE mx_origin.objects (
    uid UUID PRIMARY KEY, operation_uid UUID NOT NULL UNIQUE,
    logical_key TEXT NOT NULL, total_bytes BIGINT NOT NULL CHECK(total_bytes>=0), content_type TEXT NOT NULL,
    node_uid UUID NOT NULL, pool_id TEXT NOT NULL, generation BIGINT NOT NULL,
    link_key TEXT UNIQUE, part_bytes BIGINT,
    state TEXT NOT NULL DEFAULT 'reserved' CHECK(state IN ('reserved','allocating','allocated','ready','retiring','purged','abandoned')),
    revision BIGINT NOT NULL DEFAULT 1 CHECK(revision>0),
    lease_owner UUID, lease_until TIMESTAMPTZ, fence BIGINT NOT NULL DEFAULT 0 CHECK(fence>=0),
    FOREIGN KEY(node_uid,pool_id,generation) REFERENCES mx_origin.storage_pools(node_uid,pool_id,generation) ON DELETE RESTRICT,
    CHECK((state IN ('reserved','allocating','abandoned') AND link_key IS NULL AND part_bytes IS NULL) OR
          (state IN ('allocated','ready','retiring','purged') AND link_key IS NOT NULL AND part_bytes>0 AND part_bytes<=1073741824)),
    CHECK((lease_owner IS NULL)=(lease_until IS NULL))
);
CREATE INDEX origin_objects_node ON mx_origin.objects(node_uid,state);
CREATE TABLE mx_origin.part_receipts (
    object_uid UUID NOT NULL REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
    part_index BIGINT NOT NULL CHECK(part_index>=0), sha256 TEXT NOT NULL CHECK(sha256 ~ '^[0-9a-f]{64}$'),
    PRIMARY KEY(object_uid,part_index)
);
CREATE TABLE mx_origin.object_references (
    object_uid UUID NOT NULL REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
    owner_kind TEXT NOT NULL, owner_uid TEXT NOT NULL,
    PRIMARY KEY(object_uid,owner_kind,owner_uid)
);
CREATE TABLE mx_origin.retention_pins (
    pin_uid UUID PRIMARY KEY, object_uid UUID NOT NULL REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
    kind TEXT NOT NULL CHECK(kind IN ('reader','backup'))
);
CREATE INDEX origin_pins_object ON mx_origin.retention_pins(object_uid);
CREATE TABLE mx_origin.purge_jobs (
    object_uid UUID PRIMARY KEY REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
    lease_owner UUID, lease_until TIMESTAMPTZ, fence BIGINT NOT NULL DEFAULT 0,
    CHECK((lease_owner IS NULL)=(lease_until IS NULL))
);

-- Also journal late allocation replies, even if their worker has lost its lease.
-- They can contain no payload until an allocation is accepted by the catalogue.
CREATE TABLE mx_origin.allocation_observations (
    object_uid UUID NOT NULL REFERENCES mx_origin.objects(uid) ON DELETE RESTRICT,
    link_key TEXT NOT NULL UNIQUE, part_bytes BIGINT NOT NULL CHECK(part_bytes>0),
    observed_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(object_uid,link_key)
);

CREATE FUNCTION mx_origin.guard_reference() RETURNS TRIGGER LANGUAGE plpgsql AS $$
DECLARE current_state TEXT;
BEGIN
    IF TG_OP='UPDATE' THEN RAISE EXCEPTION 'Origin references and pins are immutable' USING ERRCODE='23514'; END IF;
    SELECT state INTO current_state FROM mx_origin.objects WHERE uid=NEW.object_uid FOR UPDATE;
    IF current_state IS DISTINCT FROM 'ready' THEN
        RAISE EXCEPTION 'Origin object is not ready for a retained reference' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER origin_reference_guard BEFORE INSERT OR UPDATE ON mx_origin.object_references
FOR EACH ROW EXECUTE FUNCTION mx_origin.guard_reference();
CREATE TRIGGER origin_pin_guard BEFORE INSERT OR UPDATE ON mx_origin.retention_pins
FOR EACH ROW EXECUTE FUNCTION mx_origin.guard_reference();

CREATE FUNCTION mx_origin.guard_receipt() RETURNS TRIGGER LANGUAGE plpgsql AS $$
DECLARE o mx_origin.objects%ROWTYPE;
BEGIN
    IF TG_OP='UPDATE' THEN RAISE EXCEPTION 'Origin part receipts are immutable' USING ERRCODE='23514'; END IF;
    SELECT * INTO o FROM mx_origin.objects WHERE uid=NEW.object_uid FOR UPDATE;
    IF o.state IS DISTINCT FROM 'allocated' OR NEW.part_index >= o.total_bytes/o.part_bytes + (o.total_bytes%o.part_bytes>0)::INTEGER THEN
        RAISE EXCEPTION 'Origin object no longer accepts this part' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER origin_receipt_guard BEFORE INSERT OR UPDATE ON mx_origin.part_receipts
FOR EACH ROW EXECUTE FUNCTION mx_origin.guard_receipt();

CREATE FUNCTION mx_origin.guard_object() RETURNS TRIGGER LANGUAGE plpgsql AS $$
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
        (OLD.state='allocated' AND NEW.state='ready') OR
        (OLD.state='ready' AND NEW.state='retiring') OR
        (OLD.state='retiring' AND NEW.state='purged')) THEN
        RAISE EXCEPTION 'Invalid Origin object lifecycle transition' USING ERRCODE='23514';
    END IF;
    IF NEW.state='ready' AND OLD.state<>'ready' THEN
        SELECT count(*) INTO count_parts FROM mx_origin.part_receipts WHERE object_uid=NEW.uid;
        IF count_parts<>NEW.total_bytes/NEW.part_bytes + (NEW.total_bytes%NEW.part_bytes>0)::INTEGER THEN
            RAISE EXCEPTION 'Origin object has unconfirmed parts' USING ERRCODE='23514';
        END IF;
    END IF;
    IF NEW.state='retiring' AND OLD.state<>'retiring' AND (
        EXISTS(SELECT 1 FROM mx_origin.object_references WHERE object_uid=NEW.uid) OR
        EXISTS(SELECT 1 FROM mx_origin.retention_pins WHERE object_uid=NEW.uid)) THEN
        RAISE EXCEPTION 'Origin object still has retained references or pins' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER origin_object_guard BEFORE UPDATE ON mx_origin.objects
FOR EACH ROW EXECUTE FUNCTION mx_origin.guard_object();

CREATE FUNCTION mx_origin.object_transition() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.state='allocated' AND NEW.state='ready' THEN
        UPDATE mx_origin.storage_pools SET reserved_bytes=reserved_bytes-NEW.total_bytes, committed_bytes=committed_bytes+NEW.total_bytes
        WHERE node_uid=NEW.node_uid AND pool_id=NEW.pool_id AND generation=NEW.generation;
    ELSIF OLD.state='reserved' AND NEW.state='abandoned' THEN
        UPDATE mx_origin.storage_pools SET reserved_bytes=reserved_bytes-NEW.total_bytes
        WHERE node_uid=NEW.node_uid AND pool_id=NEW.pool_id AND generation=NEW.generation;
    ELSIF OLD.state='ready' AND NEW.state='retiring' THEN
        INSERT INTO mx_origin.purge_jobs(object_uid) VALUES(NEW.uid);
    ELSIF OLD.state='retiring' AND NEW.state='purged' THEN
        UPDATE mx_origin.storage_pools SET committed_bytes=committed_bytes-NEW.total_bytes
        WHERE node_uid=NEW.node_uid AND pool_id=NEW.pool_id AND generation=NEW.generation;
        DELETE FROM mx_origin.purge_jobs WHERE object_uid=NEW.uid;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER origin_object_transition AFTER UPDATE OF state ON mx_origin.objects
FOR EACH ROW EXECUTE FUNCTION mx_origin.object_transition();
