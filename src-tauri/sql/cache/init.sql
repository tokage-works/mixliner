-- Mixliner 専用。ほかの DB と接続を共有しない。
BEGIN;
CREATE TABLE IF NOT EXISTS cache_entry (
    kind        TEXT NOT NULL,
    file_id     BLOB NOT NULL,
    revision    BLOB NOT NULL,
    payload     TEXT NOT NULL,
    checksum    BLOB NOT NULL,
    PRIMARY KEY (kind, file_id)
) WITHOUT ROWID;
PRAGMA application_id = 0x4d584c43;
PRAGMA user_version = 1;
COMMIT;
