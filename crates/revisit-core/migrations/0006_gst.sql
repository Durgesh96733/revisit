-- Phase 5b: GST module. Registrations with effective dates and their own
-- invoice series, place of supply and buyer details per bill, customers'
-- GSTINs, filed periods and a record of every GST export.

-- Each GST status the business has had, from its effective date. A change
-- of status starts a new invoice series; old bills keep theirs.
CREATE TABLE tax_registrations (
    id             INTEGER PRIMARY KEY,
    status         TEXT NOT NULL CHECK (status IN ('unregistered', 'regular', 'composition')),
    gstin          TEXT CHECK (gstin IS NULL OR length(gstin) = 15),
    legal_name     TEXT CHECK (legal_name IS NULL OR length(legal_name) BETWEEN 1 AND 100),
    trade_name     TEXT NOT NULL CHECK (length(trade_name) BETWEEN 1 AND 100),
    address        TEXT NOT NULL DEFAULT '' CHECK (length(address) <= 300),
    effective_from TEXT NOT NULL UNIQUE,      -- YYYY-MM-DD (IST)
    series         TEXT NOT NULL UNIQUE CHECK (length(series) BETWEEN 1 AND 5),
    created_by     INTEGER REFERENCES users (id),
    created_at     INTEGER NOT NULL,
    CHECK ((status = 'unregistered') = (gstin IS NULL))
) STRICT;

CREATE TRIGGER tax_registrations_no_update BEFORE UPDATE ON tax_registrations
BEGIN
    SELECT RAISE(ABORT, 'tax registrations cannot be changed');
END;

-- Only a change that hasn't started yet (and has no bills) can be withdrawn.
CREATE TRIGGER tax_registrations_delete_pending_only BEFORE DELETE ON tax_registrations
WHEN OLD.effective_from <= date('now', '+330 minutes')
  OR EXISTS (SELECT 1 FROM invoices WHERE series = OLD.series)
BEGIN
    SELECT RAISE(ABORT, 'a registration in use cannot be removed');
END;

-- The status chosen at setup, effective from the beginning.
INSERT INTO tax_registrations (status, gstin, legal_name, trade_name, address, effective_from, series, created_at)
SELECT json_extract(value, '$.gstStatus'),
       CASE WHEN json_extract(value, '$.gstStatus') = 'unregistered' THEN NULL ELSE json_extract(value, '$.gstin') END,
       CASE WHEN json_extract(value, '$.gstStatus') = 'unregistered' THEN NULL ELSE json_extract(value, '$.legalName') END,
       json_extract(value, '$.name'),
       COALESCE(json_extract(value, '$.address'), ''),
       '2000-01-01',
       json_extract(value, '$.invoicePrefix'),
       CAST(strftime('%s', 'now') AS INTEGER)
FROM settings WHERE key = 'business';

-- GST details of each bill and credit note: which registration it was
-- issued under, place of supply, and the buyer for business (B2B) bills.
CREATE TABLE invoice_gst (
    invoice_id      INTEGER PRIMARY KEY REFERENCES invoices (id),
    registration_id INTEGER NOT NULL REFERENCES tax_registrations (id),
    pos_code        TEXT NOT NULL CHECK (length(pos_code) = 2),
    pos_reason      TEXT CHECK (pos_reason IS NULL OR length(pos_reason) BETWEEN 3 AND 200),
    buyer_gstin     TEXT CHECK (buyer_gstin IS NULL OR length(buyer_gstin) = 15),
    buyer_name      TEXT CHECK (buyer_name IS NULL OR length(buyer_name) BETWEEN 1 AND 100),
    buyer_address   TEXT CHECK (buyer_address IS NULL OR length(buyer_address) <= 300),
    CHECK ((buyer_gstin IS NULL) = (buyer_name IS NULL))
) STRICT;

CREATE TRIGGER invoice_gst_immutable_u BEFORE UPDATE ON invoice_gst
BEGIN
    SELECT RAISE(ABORT, 'invoice GST details are immutable');
END;
CREATE TRIGGER invoice_gst_immutable_d BEFORE DELETE ON invoice_gst
BEGIN
    SELECT RAISE(ABORT, 'invoice GST details are immutable');
END;

-- A business customer's GST details, filled in for their next bill.
ALTER TABLE customers ADD COLUMN gstin TEXT CHECK (gstin IS NULL OR length(gstin) = 15);
ALTER TABLE customers ADD COLUMN gst_name TEXT CHECK (gst_name IS NULL OR length(gst_name) BETWEEN 1 AND 100);
ALTER TABLE customers ADD COLUMN gst_address TEXT CHECK (gst_address IS NULL OR length(gst_address) <= 300);

-- Periods the owner has marked as filed. No bill can be dated inside one.
CREATE TABLE gst_filings (
    id        INTEGER PRIMARY KEY,
    from_date TEXT NOT NULL UNIQUE,
    to_date   TEXT NOT NULL CHECK (to_date >= from_date),
    filed_by  INTEGER NOT NULL REFERENCES users (id),
    filed_at  INTEGER NOT NULL
) STRICT;

CREATE TRIGGER gst_filings_immutable_u BEFORE UPDATE ON gst_filings
BEGIN
    SELECT RAISE(ABORT, 'filed periods cannot be changed');
END;
CREATE TRIGGER gst_filings_immutable_d BEFORE DELETE ON gst_filings
BEGIN
    SELECT RAISE(ABORT, 'filed periods cannot be changed');
END;

CREATE TRIGGER invoices_not_in_filed_period BEFORE INSERT ON invoices
WHEN EXISTS (SELECT 1 FROM gst_filings f WHERE NEW.business_date BETWEEN f.from_date AND f.to_date)
BEGIN
    SELECT RAISE(ABORT, 'this period has been filed');
END;

-- Every GST export, with a hash of the bills it covered. If the bills of
-- that period ever change, the hash no longer matches and the app warns.
CREATE TABLE gst_exports (
    id         INTEGER PRIMARY KEY,
    kind       TEXT NOT NULL CHECK (kind IN ('gstr1', 'gstr3b', 'pack', 'registers')),
    from_date  TEXT NOT NULL,
    to_date    TEXT NOT NULL CHECK (to_date >= from_date),
    data_hash  TEXT NOT NULL CHECK (length(data_hash) = 64),
    invoices   INTEGER NOT NULL CHECK (invoices >= 0),
    user_id    INTEGER NOT NULL REFERENCES users (id),
    created_at INTEGER NOT NULL
) STRICT;

CREATE TRIGGER gst_exports_immutable_u BEFORE UPDATE ON gst_exports
BEGIN
    SELECT RAISE(ABORT, 'export records cannot be changed');
END;
CREATE TRIGGER gst_exports_immutable_d BEFORE DELETE ON gst_exports
BEGIN
    SELECT RAISE(ABORT, 'export records cannot be changed');
END;
