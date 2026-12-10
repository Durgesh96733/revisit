-- Phase 3: customers, invoices (bills, bills of supply, credit notes),
-- payments, visits, numbering, parked bills, loyalty redemptions, day-end.

CREATE TABLE consent_texts (
    version TEXT PRIMARY KEY,
    text    TEXT NOT NULL
) STRICT;

CREATE TABLE customers (
    id                   INTEGER PRIMARY KEY,
    phone_e164           TEXT NOT NULL UNIQUE CHECK (phone_e164 GLOB '+91[6-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]'),
    name                 TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
    dob_day              INTEGER CHECK (dob_day IS NULL OR dob_day BETWEEN 1 AND 31),
    dob_month            INTEGER CHECK (dob_month IS NULL OR dob_month BETWEEN 1 AND 12),
    dob_year             INTEGER CHECK (dob_year IS NULL OR dob_year BETWEEN 1900 AND 2100),
    anniversary_day      INTEGER CHECK (anniversary_day IS NULL OR anniversary_day BETWEEN 1 AND 31),
    anniversary_month    INTEGER CHECK (anniversary_month IS NULL OR anniversary_month BETWEEN 1 AND 12),
    notes                TEXT NOT NULL DEFAULT '' CHECK (length(notes) <= 500),
    marketing_consent    INTEGER NOT NULL DEFAULT 0 CHECK (marketing_consent IN (0, 1)),
    consent_text_version TEXT REFERENCES consent_texts (version),
    consent_at           INTEGER,
    consent_by_user      INTEGER REFERENCES users (id),
    opted_out_at         INTEGER,
    created_by_user      INTEGER REFERENCES users (id),
    created_at           INTEGER NOT NULL,
    updated_at           INTEGER NOT NULL,
    erased_at            INTEGER,
    CHECK (marketing_consent = 0 OR (consent_text_version IS NOT NULL AND consent_at IS NOT NULL))
) STRICT;

-- Gap-free numbering: one counter per series per financial year, advanced
-- only inside the transaction that saves the document.
CREATE TABLE invoice_counters (
    series TEXT NOT NULL,
    fy     TEXT NOT NULL,
    last   INTEGER NOT NULL CHECK (last >= 0),
    PRIMARY KEY (series, fy)
) STRICT;

CREATE TABLE invoices (
    id                INTEGER PRIMARY KEY,
    number            TEXT NOT NULL UNIQUE CHECK (length(number) BETWEEN 1 AND 16),
    series            TEXT NOT NULL,
    fy                TEXT NOT NULL,
    seq               INTEGER NOT NULL CHECK (seq >= 1),
    doc_type          TEXT NOT NULL CHECK (doc_type IN ('tax_invoice', 'bill_of_supply', 'credit_note')),
    customer_id       INTEGER REFERENCES customers (id),
    user_id           INTEGER NOT NULL REFERENCES users (id),
    approved_by       INTEGER REFERENCES users (id),
    created_at        INTEGER NOT NULL,
    business_date     TEXT NOT NULL,          -- YYYY-MM-DD in IST
    prices_include_tax INTEGER NOT NULL CHECK (prices_include_tax IN (0, 1)),
    inter_state       INTEGER NOT NULL DEFAULT 0 CHECK (inter_state IN (0, 1)),
    subtotal_paise    INTEGER NOT NULL CHECK (subtotal_paise >= 0),
    discount_paise    INTEGER NOT NULL CHECK (discount_paise >= 0),
    taxable_paise     INTEGER NOT NULL CHECK (taxable_paise >= 0),
    cgst_paise        INTEGER NOT NULL CHECK (cgst_paise >= 0),
    sgst_paise        INTEGER NOT NULL CHECK (sgst_paise >= 0),
    igst_paise        INTEGER NOT NULL CHECK (igst_paise >= 0),
    tax_paise         INTEGER NOT NULL CHECK (tax_paise = cgst_paise + sgst_paise + igst_paise),
    roundoff_paise    INTEGER NOT NULL CHECK (roundoff_paise BETWEEN -50 AND 50),
    total_paise       INTEGER NOT NULL CHECK (total_paise = taxable_paise + tax_paise + roundoff_paise),
    loyalty_paise     INTEGER NOT NULL DEFAULT 0 CHECK (loyalty_paise >= 0),
    status            TEXT NOT NULL DEFAULT 'final' CHECK (status IN ('final', 'cancelled')),
    cancels_invoice_id INTEGER REFERENCES invoices (id),
    cancel_reason     TEXT CHECK (cancel_reason IS NULL OR length(cancel_reason) BETWEEN 3 AND 200),
    prev_hash         TEXT NOT NULL,
    hash              TEXT NOT NULL UNIQUE,
    UNIQUE (series, fy, seq),
    CHECK ((doc_type = 'credit_note') = (cancels_invoice_id IS NOT NULL))
) STRICT;

CREATE INDEX invoices_by_date ON invoices (business_date);
CREATE INDEX invoices_by_customer ON invoices (customer_id);

-- Saved bills are immutable. Only two changes are allowed:
--  * sealing: a row inserted with a 'pending-' hash gets its real chain hash
--    once (in the same transaction that wrote its lines and payments);
--  * final -> cancelled (together with issuing a credit note).
CREATE TRIGGER invoices_no_delete BEFORE DELETE ON invoices
BEGIN
    SELECT RAISE(ABORT, 'invoices cannot be deleted');
END;

CREATE TRIGGER invoices_only_cancel BEFORE UPDATE ON invoices
WHEN NOT (
        NEW.id = OLD.id AND NEW.number = OLD.number AND NEW.series = OLD.series AND NEW.fy = OLD.fy
          AND NEW.seq = OLD.seq AND NEW.doc_type = OLD.doc_type AND NEW.customer_id IS OLD.customer_id
          AND NEW.user_id = OLD.user_id AND NEW.approved_by IS OLD.approved_by AND NEW.created_at = OLD.created_at
          AND NEW.business_date = OLD.business_date AND NEW.prices_include_tax = OLD.prices_include_tax
          AND NEW.inter_state = OLD.inter_state AND NEW.subtotal_paise = OLD.subtotal_paise
          AND NEW.discount_paise = OLD.discount_paise AND NEW.taxable_paise = OLD.taxable_paise
          AND NEW.cgst_paise = OLD.cgst_paise AND NEW.sgst_paise = OLD.sgst_paise AND NEW.igst_paise = OLD.igst_paise
          AND NEW.tax_paise = OLD.tax_paise AND NEW.roundoff_paise = OLD.roundoff_paise
          AND NEW.total_paise = OLD.total_paise AND NEW.loyalty_paise = OLD.loyalty_paise
          AND NEW.cancels_invoice_id IS OLD.cancels_invoice_id AND NEW.cancel_reason IS OLD.cancel_reason
        AND (
            (OLD.hash GLOB 'pending-*' AND NEW.hash NOT GLOB 'pending-*' AND NEW.status = OLD.status)
         OR (OLD.status = 'final' AND NEW.status = 'cancelled' AND OLD.hash NOT GLOB 'pending-*'
             AND NEW.hash = OLD.hash AND NEW.prev_hash = OLD.prev_hash
             AND EXISTS (SELECT 1 FROM invoices cn WHERE cn.cancels_invoice_id = OLD.id AND cn.hash NOT GLOB 'pending-*'))
        ))
BEGIN
    SELECT RAISE(ABORT, 'invoices are immutable');
END;

CREATE TABLE invoice_lines (
    id                   INTEGER PRIMARY KEY,
    invoice_id           INTEGER NOT NULL REFERENCES invoices (id),
    line_no              INTEGER NOT NULL,
    item_id              INTEGER REFERENCES items (id),
    name_snapshot        TEXT NOT NULL,
    variant_snapshot     TEXT,
    hsn_sac_snapshot     TEXT,
    unit_price_paise     INTEGER NOT NULL CHECK (unit_price_paise >= 0),
    qty                  INTEGER NOT NULL CHECK (qty >= 1),
    gross_paise          INTEGER NOT NULL CHECK (gross_paise = unit_price_paise * qty),
    discount_paise       INTEGER NOT NULL CHECK (discount_paise BETWEEN 0 AND gross_paise),
    taxable_paise        INTEGER NOT NULL CHECK (taxable_paise >= 0),
    gst_rate_bp          INTEGER NOT NULL CHECK (gst_rate_bp BETWEEN 0 AND 4000),
    cgst_paise           INTEGER NOT NULL CHECK (cgst_paise >= 0),
    sgst_paise           INTEGER NOT NULL CHECK (sgst_paise >= 0),
    igst_paise           INTEGER NOT NULL CHECK (igst_paise >= 0),
    staff_id             INTEGER REFERENCES users (id),
    UNIQUE (invoice_id, line_no)
) STRICT;

CREATE TRIGGER invoice_lines_immutable_u BEFORE UPDATE ON invoice_lines
BEGIN
    SELECT RAISE(ABORT, 'invoice lines are immutable');
END;
CREATE TRIGGER invoice_lines_immutable_d BEFORE DELETE ON invoice_lines
BEGIN
    SELECT RAISE(ABORT, 'invoice lines are immutable');
END;

CREATE TABLE payments (
    id           INTEGER PRIMARY KEY,
    invoice_id   INTEGER NOT NULL REFERENCES invoices (id),
    mode         TEXT NOT NULL CHECK (mode IN ('cash', 'upi', 'card', 'other')),
    amount_paise INTEGER NOT NULL CHECK (amount_paise > 0),
    reference    TEXT CHECK (reference IS NULL OR length(reference) <= 40)
) STRICT;

CREATE TRIGGER payments_immutable_u BEFORE UPDATE ON payments
BEGIN
    SELECT RAISE(ABORT, 'payments are immutable');
END;
CREATE TRIGGER payments_immutable_d BEFORE DELETE ON payments
BEGIN
    SELECT RAISE(ABORT, 'payments are immutable');
END;

-- One counted visit per customer per day (derived from active bills).
CREATE TABLE visits (
    customer_id INTEGER NOT NULL REFERENCES customers (id),
    date        TEXT NOT NULL,
    source      TEXT NOT NULL CHECK (source IN ('invoice', 'checkin')),
    invoice_id  INTEGER REFERENCES invoices (id),
    PRIMARY KEY (customer_id, date)
) STRICT;

CREATE TABLE loyalty_redemptions (
    id            INTEGER PRIMARY KEY,
    customer_id   INTEGER NOT NULL REFERENCES customers (id),
    milestone     INTEGER NOT NULL,
    invoice_id    INTEGER NOT NULL REFERENCES invoices (id),
    amount_paise  INTEGER NOT NULL CHECK (amount_paise >= 0),
    user_id       INTEGER NOT NULL REFERENCES users (id),
    voided        INTEGER NOT NULL DEFAULT 0 CHECK (voided IN (0, 1)),
    created_at    INTEGER NOT NULL
) STRICT;

-- At most one live redemption per customer per milestone.
CREATE UNIQUE INDEX loyalty_once ON loyalty_redemptions (customer_id, milestone) WHERE voided = 0;

CREATE TABLE parked_bills (
    id         INTEGER PRIMARY KEY,
    label      TEXT NOT NULL CHECK (length(label) <= 40),
    json       TEXT NOT NULL CHECK (length(json) <= 200000),
    user_id    INTEGER NOT NULL REFERENCES users (id),
    created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE day_closings (
    id               INTEGER PRIMARY KEY,
    business_date    TEXT NOT NULL UNIQUE,
    opening_paise    INTEGER NOT NULL CHECK (opening_paise >= 0),
    expected_paise   INTEGER NOT NULL,
    counted_paise    INTEGER NOT NULL CHECK (counted_paise >= 0),
    difference_paise INTEGER NOT NULL CHECK (difference_paise = counted_paise - expected_paise),
    note             TEXT NOT NULL DEFAULT '' CHECK (length(note) <= 300),
    user_id          INTEGER NOT NULL REFERENCES users (id),
    closed_at        INTEGER NOT NULL
) STRICT;

CREATE TRIGGER day_closings_immutable_u BEFORE UPDATE ON day_closings
BEGIN
    SELECT RAISE(ABORT, 'day closings are immutable');
END;
CREATE TRIGGER day_closings_immutable_d BEFORE DELETE ON day_closings
BEGIN
    SELECT RAISE(ABORT, 'day closings are immutable');
END;

-- Highest wall-clock time ever seen; billing is blocked if the clock goes
-- back before it (anti-backdating).
CREATE TABLE clock_guard (
    id        INTEGER PRIMARY KEY CHECK (id = 1),
    last_seen INTEGER NOT NULL
) STRICT;
