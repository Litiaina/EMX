-- Fold Latin diacritics without depending on an unaccent dictionary or ICU.
-- NFC at the end preserves canonical equivalence for other scripts.
CREATE FUNCTION mx_workspace.search_key(value TEXT) RETURNS TEXT
LANGUAGE SQL IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE WHEN octet_length(value) = char_length(value) THEN lower(value)
        ELSE normalize(lower(regexp_replace(
            normalize(value, NFD), U&'([A-Za-z])[\0300-\036f]+', '\1', 'g'
        )), NFC) END
$$;

CREATE INDEX workspace_record_values_search_key ON mx_workspace.record_values
    USING gin ((mx_workspace.search_key(value #>> '{}')) gin_trgm_ops)
    WHERE jsonb_typeof(value) <> 'array';
CREATE INDEX workspace_record_files_search_key ON mx_workspace.record_files
    USING gin ((mx_workspace.search_key(file_name)) gin_trgm_ops) WHERE deleted_at IS NULL;
CREATE INDEX workspace_message_search_key ON mx_workspace.messages
    USING gin ((mx_workspace.search_key(body)) gin_trgm_ops)
    WHERE deleted_at IS NULL AND event_kind IS NULL;
CREATE INDEX workspace_message_files_search_key ON mx_workspace.message_files
    USING gin ((mx_workspace.search_key(file_name)) gin_trgm_ops) WHERE deleted_at IS NULL;
CREATE INDEX workspace_drive_search_key ON mx_workspace.drive_items
    USING gin ((mx_workspace.search_key(name)) gin_trgm_ops) WHERE trashed_at IS NULL;

DROP INDEX mx_workspace.workspace_message_file_search_name;
DROP INDEX mx_workspace.workspace_drive_file_search_name;

-- Keep the extracted text and rebuild its lexemes from the same search key.
ALTER TABLE mx_workspace.file_search_sections DROP COLUMN tokens;
ALTER TABLE mx_workspace.file_search_sections ADD COLUMN tokens tsvector
    GENERATED ALWAYS AS (to_tsvector('pg_catalog.simple', mx_workspace.search_key(body))) STORED;
CREATE INDEX workspace_file_search_tokens ON mx_workspace.file_search_sections USING gin(tokens);
