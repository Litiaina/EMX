-- Exact integer balances and immutable evidence. Per-book, per-kind counters
-- hold their lock until commit, so pagination cannot skip a late lower sequence.
CREATE TABLE mx_workspace.book_sequences (
    module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE RESTRICT,
    kind TEXT NOT NULL,
    last_value BIGINT NOT NULL CHECK(last_value>0),
    PRIMARY KEY(module_uid,kind)
);
CREATE TABLE mx_workspace.book_audit (
    module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE RESTRICT,
    sequence BIGINT NOT NULL, actor_uid TEXT NOT NULL, event TEXT NOT NULL,
    evidence JSONB NOT NULL, created_at BIGINT NOT NULL,
    PRIMARY KEY(module_uid,sequence)
);
CREATE TABLE mx_workspace.book_accounts (
    uid TEXT PRIMARY KEY, module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE RESTRICT,
    sequence BIGINT NOT NULL, code TEXT NOT NULL, name TEXT NOT NULL,
    category TEXT NOT NULL CHECK(category IN ('asset','liability','equity','income','expense')),
    debit BIGINT NOT NULL DEFAULT 0 CHECK(debit>=0), credit BIGINT NOT NULL DEFAULT 0 CHECK(credit>=0),
    UNIQUE(module_uid,sequence), UNIQUE(module_uid,code), UNIQUE(uid,module_uid)
);
CREATE TABLE mx_workspace.book_journals (
    uid TEXT PRIMARY KEY, module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE RESTRICT,
    sequence BIGINT NOT NULL, date TEXT NOT NULL, description TEXT NOT NULL,
    actor_uid TEXT NOT NULL, source_uid TEXT, source_revision BIGINT, snapshot_uid TEXT,
    reversal_of TEXT UNIQUE, created_at BIGINT NOT NULL,
    creation_transaction xid8 NOT NULL DEFAULT pg_current_xact_id(),
    UNIQUE(module_uid,sequence), UNIQUE(uid,module_uid),
    FOREIGN KEY(reversal_of,module_uid) REFERENCES mx_workspace.book_journals(uid,module_uid) ON DELETE RESTRICT,
    FOREIGN KEY(source_uid,module_uid) REFERENCES mx_workspace.records(uid,module_uid) ON DELETE RESTRICT,
    FOREIGN KEY(snapshot_uid,source_uid,source_revision) REFERENCES mx_workspace.record_versions(uid,record_uid,revision) ON DELETE RESTRICT,
    CHECK((source_uid IS NULL AND source_revision IS NULL AND snapshot_uid IS NULL) OR
          (source_uid IS NOT NULL AND source_revision IS NOT NULL AND snapshot_uid IS NOT NULL))
);
CREATE TABLE mx_workspace.book_lines (
    journal_uid TEXT NOT NULL, module_uid TEXT NOT NULL, position BIGINT NOT NULL CHECK(position>=0),
    account_uid TEXT NOT NULL, account_code TEXT NOT NULL, account_name TEXT NOT NULL,
    debit BIGINT NOT NULL CHECK(debit>=0), credit BIGINT NOT NULL CHECK(credit>=0),
    PRIMARY KEY(journal_uid,position), UNIQUE(journal_uid,account_uid),
    FOREIGN KEY(journal_uid,module_uid) REFERENCES mx_workspace.book_journals(uid,module_uid) ON DELETE RESTRICT,
    FOREIGN KEY(account_uid,module_uid) REFERENCES mx_workspace.book_accounts(uid,module_uid) ON DELETE RESTRICT,
    CHECK((debit>0 AND credit=0) OR (credit>0 AND debit=0))
);
CREATE TABLE mx_workspace.book_items (
    uid TEXT PRIMARY KEY, module_uid TEXT NOT NULL REFERENCES mx_workspace.modules(uid) ON DELETE RESTRICT,
    sequence BIGINT NOT NULL, code TEXT NOT NULL, name TEXT NOT NULL, unit TEXT NOT NULL,
    on_hand BIGINT NOT NULL DEFAULT 0, reserved BIGINT NOT NULL DEFAULT 0,
    UNIQUE(module_uid,sequence), UNIQUE(module_uid,code), UNIQUE(uid,module_uid),
    CHECK(on_hand>=0 AND reserved>=0 AND reserved<=on_hand)
);
CREATE TABLE mx_workspace.book_reservations (
    uid TEXT PRIMARY KEY, module_uid TEXT NOT NULL, sequence BIGINT NOT NULL,
    item_uid TEXT NOT NULL, quantity BIGINT NOT NULL CHECK(quantity>0),
    status TEXT NOT NULL CHECK(status IN ('held','released','consumed')),
    note TEXT NOT NULL, actor_uid TEXT NOT NULL, created_at BIGINT NOT NULL,
    UNIQUE(module_uid,sequence), UNIQUE(uid,module_uid,item_uid),
    FOREIGN KEY(item_uid,module_uid) REFERENCES mx_workspace.book_items(uid,module_uid) ON DELETE RESTRICT
);
CREATE TABLE mx_workspace.book_stock_events (
    uid TEXT PRIMARY KEY, module_uid TEXT NOT NULL, sequence BIGINT NOT NULL,
    item_uid TEXT NOT NULL, movement TEXT NOT NULL CHECK(movement IN ('receive','issue','reserve','release','consume')),
    quantity BIGINT NOT NULL CHECK(quantity>0), on_hand BIGINT NOT NULL, reserved BIGINT NOT NULL,
    note TEXT NOT NULL, actor_uid TEXT NOT NULL, source_uid TEXT, source_revision BIGINT,
    snapshot_uid TEXT, reservation_uid TEXT, created_at BIGINT NOT NULL,
    UNIQUE(module_uid,sequence),
    FOREIGN KEY(item_uid,module_uid) REFERENCES mx_workspace.book_items(uid,module_uid) ON DELETE RESTRICT,
    FOREIGN KEY(reservation_uid,module_uid,item_uid) REFERENCES mx_workspace.book_reservations(uid,module_uid,item_uid) ON DELETE RESTRICT,
    FOREIGN KEY(source_uid,module_uid) REFERENCES mx_workspace.records(uid,module_uid) ON DELETE RESTRICT,
    FOREIGN KEY(snapshot_uid,source_uid,source_revision) REFERENCES mx_workspace.record_versions(uid,record_uid,revision) ON DELETE RESTRICT,
    CHECK(on_hand>=0 AND reserved>=0 AND reserved<=on_hand),
    CHECK((source_uid IS NULL AND source_revision IS NULL AND snapshot_uid IS NULL) OR
          (source_uid IS NOT NULL AND source_revision IS NOT NULL AND snapshot_uid IS NOT NULL))
);
CREATE FUNCTION mx_workspace.immutable_book_evidence() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION USING ERRCODE='23514',MESSAGE='Operational book evidence is immutable; use a compensating entry';
END $$;
DO $$ DECLARE name TEXT; BEGIN
    FOREACH name IN ARRAY ARRAY['book_audit','book_journals','book_lines','book_stock_events'] LOOP
        EXECUTE format('CREATE TRIGGER origin_%I_immutable BEFORE UPDATE OR DELETE ON mx_workspace.%I FOR EACH ROW EXECUTE FUNCTION mx_workspace.immutable_book_evidence()',name,name);
    END LOOP;
END $$;
CREATE FUNCTION mx_workspace.guard_book_reservation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.uid,NEW.module_uid,NEW.sequence,NEW.item_uid,NEW.quantity,NEW.note,NEW.actor_uid,NEW.created_at)
       IS DISTINCT FROM (OLD.uid,OLD.module_uid,OLD.sequence,OLD.item_uid,OLD.quantity,OLD.note,OLD.actor_uid,OLD.created_at)
       OR OLD.status<>'held' OR NEW.status NOT IN ('released','consumed') THEN
        RAISE EXCEPTION USING ERRCODE='23514',MESSAGE='Reservation identity and completed decisions are immutable';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER origin_reservation_transition BEFORE UPDATE ON mx_workspace.book_reservations
FOR EACH ROW EXECUTE FUNCTION mx_workspace.guard_book_reservation();
CREATE TRIGGER origin_reservation_retention BEFORE DELETE ON mx_workspace.book_reservations
FOR EACH ROW EXECUTE FUNCTION mx_workspace.immutable_book_evidence();
CREATE FUNCTION mx_workspace.guard_book_line_publication() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS(SELECT 1 FROM mx_workspace.book_journals
        WHERE uid=NEW.journal_uid AND creation_transaction=pg_current_xact_id()) THEN
        RAISE EXCEPTION USING ERRCODE='23514',MESSAGE='Lines must publish with their original journal';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER origin_book_line_publication BEFORE INSERT ON mx_workspace.book_lines
FOR EACH ROW EXECUTE FUNCTION mx_workspace.guard_book_line_publication();
CREATE FUNCTION mx_workspace.guard_balanced_book_journal() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE n BIGINT; d NUMERIC; c NUMERIC;
BEGIN
    SELECT count(*),coalesce(sum(debit),0),coalesce(sum(credit),0) INTO n,d,c
        FROM mx_workspace.book_lines WHERE journal_uid=NEW.uid;
    IF n<2 OR n>100 OR d<>c OR d<=0 OR d>9223372036854775807 THEN
        RAISE EXCEPTION USING ERRCODE='23514',MESSAGE='A journal must publish 2-100 balanced exact-integer lines';
    END IF;
    RETURN NEW;
END $$;
CREATE CONSTRAINT TRIGGER origin_balanced_journal AFTER INSERT ON mx_workspace.book_journals
DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION mx_workspace.guard_balanced_book_journal();
