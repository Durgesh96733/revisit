-- Phase 2: catalog, setup draft, small binary assets (logo).

CREATE TABLE items (
    id            INTEGER PRIMARY KEY,
    type          TEXT NOT NULL CHECK (type IN ('product', 'service', 'membership')),
    name          TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
    name_key      TEXT NOT NULL,
    category      TEXT NOT NULL DEFAULT '' CHECK (length(category) <= 40),
    price_paise   INTEGER NOT NULL CHECK (price_paise BETWEEN 0 AND 100000000),
    is_free       INTEGER NOT NULL DEFAULT 0 CHECK (is_free IN (0, 1)),
    gst_rate_bp   INTEGER NOT NULL CHECK (gst_rate_bp BETWEEN 0 AND 4000),
    hsn_sac       TEXT CHECK (hsn_sac IS NULL OR (length(hsn_sac) BETWEEN 4 AND 8 AND hsn_sac NOT GLOB '*[^0-9]*')),
    duration_min  INTEGER CHECK (duration_min IS NULL OR duration_min BETWEEN 1 AND 1440),
    validity_days INTEGER CHECK (validity_days IS NULL OR validity_days BETWEEN 1 AND 3660),
    sessions      INTEGER CHECK (sessions IS NULL OR sessions BETWEEN 1 AND 1000),
    stock         INTEGER CHECK (stock IS NULL OR stock BETWEEN 0 AND 1000000),
    active        INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    -- No zero-price items unless the owner marked the item free.
    CHECK (price_paise > 0 OR is_free = 1),
    CHECK (type <> 'membership' OR validity_days IS NOT NULL)
) STRICT;

CREATE UNIQUE INDEX items_active_name ON items (name_key) WHERE active = 1;

-- Items are referenced by bills (Phase 3): deactivate, never delete.
CREATE TRIGGER items_no_delete BEFORE DELETE ON items
BEGIN
    SELECT RAISE(ABORT, 'items cannot be deleted');
END;

CREATE TABLE item_variants (
    id      INTEGER PRIMARY KEY,
    item_id INTEGER NOT NULL REFERENCES items (id),
    label   TEXT NOT NULL CHECK (length(label) BETWEEN 1 AND 30),
    stock   INTEGER CHECK (stock IS NULL OR stock BETWEEN 0 AND 1000000),
    active  INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
    UNIQUE (item_id, label)
) STRICT;

-- First-run wizard state. Nothing here is "live"; it is applied in one
-- transaction when the owner finishes the final step, then deleted.
CREATE TABLE setup_draft (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    json       TEXT NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE assets (
    key        TEXT PRIMARY KEY,
    mime       TEXT NOT NULL CHECK (mime IN ('image/png')),
    data       BLOB NOT NULL CHECK (length(data) <= 1048576),
    updated_at INTEGER NOT NULL
) STRICT;
