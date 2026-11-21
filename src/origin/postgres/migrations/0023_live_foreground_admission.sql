-- The publisher already polls live_pending every 100 ms. No component listens
-- to mx_origin_live_pending. NOTIFY there adds a global commit queue lock to
-- every business transaction and serializes WAL flushes under concurrent load.
-- Keep pending work transactional; only the bounded publication worker emits
-- the mx_origin_live_publication wake-up that live listeners actually consume.
CREATE OR REPLACE FUNCTION mx_workspace.queue_live_event() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
 INSERT INTO mx_workspace.live_pending VALUES(NEW.id);
 RETURN NEW;
END $$;
