-- Phase 5: business modules (memberships and packages, appointments,
-- stock, café tokens, clinic follow-ups, boutique alterations), reminders.
-- revisit:foreign-keys-off
-- (This migration rebuilds the messages table to allow the new reminder
-- kinds. The runner turns foreign keys off and checks them before commit.)

-- Packages (e.g. 5 haircuts prepaid) say which service they cover.
ALTER TABLE items ADD COLUMN covers_item_id INTEGER REFERENCES items (id);
-- Low-stock alert level (boutique).
ALTER TABLE items ADD COLUMN low_stock_at INTEGER CHECK (low_stock_at IS NULL OR low_stock_at BETWEEN 0 AND 100000);

-- Extra, non-money details of a saved bill. Immutable like the bill.
CREATE TABLE invoice_extras (
    invoice_id      INTEGER PRIMARY KEY REFERENCES invoices (id),
    table_token     TEXT CHECK (table_token IS NULL OR (length(table_token) BETWEEN 1 AND 8 AND table_token NOT GLOB '*[^0-9A-Za-z-]*')),
    follow_up_on    TEXT CHECK (follow_up_on IS NULL OR length(follow_up_on) = 10),
    alteration_due  TEXT CHECK (alteration_due IS NULL OR length(alteration_due) = 10)
) STRICT;
CREATE TRIGGER invoice_extras_immutable_u BEFORE UPDATE ON invoice_extras
BEGIN
    SELECT RAISE(ABORT, 'bill details are immutable');
END;
CREATE TRIGGER invoice_extras_immutable_d BEFORE DELETE ON invoice_extras
BEGIN
    SELECT RAISE(ABORT, 'bill details are immutable');
END;

-- Memberships (gym) and prepaid packages (salon), bought on a bill.
CREATE TABLE memberships (
    id              INTEGER PRIMARY KEY,
    customer_id     INTEGER NOT NULL REFERENCES customers (id),
    item_id         INTEGER NOT NULL REFERENCES items (id),
    name_snapshot   TEXT NOT NULL,
    invoice_id      INTEGER NOT NULL REFERENCES invoices (id),
    covers_item_id  INTEGER REFERENCES items (id),
    start_on        TEXT NOT NULL,
    end_on          TEXT NOT NULL,
    sessions_total  INTEGER CHECK (sessions_total IS NULL OR sessions_total >= 1),
    sessions_left   INTEGER CHECK (sessions_left IS NULL OR sessions_left >= 0),
    status          TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'frozen', 'cancelled')),
    frozen_on       TEXT,
    frozen_days     INTEGER NOT NULL DEFAULT 0 CHECK (frozen_days BETWEEN 0 AND 3660),
    created_at      INTEGER NOT NULL,
    CHECK (start_on <= end_on),
    CHECK ((sessions_total IS NULL) = (sessions_left IS NULL)),
    CHECK (sessions_left IS NULL OR sessions_left <= sessions_total),
    CHECK ((status = 'frozen') = (frozen_on IS NOT NULL))
) STRICT;
CREATE INDEX memberships_by_customer ON memberships (customer_id);
CREATE TRIGGER memberships_no_delete BEFORE DELETE ON memberships
BEGIN
    SELECT RAISE(ABORT, 'memberships cannot be deleted');
END;

-- Every session used (check-in, or a package service on a bill).
CREATE TABLE membership_uses (
    id            INTEGER PRIMARY KEY,
    membership_id INTEGER NOT NULL REFERENCES memberships (id),
    used_on       TEXT NOT NULL,
    source        TEXT NOT NULL CHECK (source IN ('checkin', 'invoice')),
    invoice_id    INTEGER REFERENCES invoices (id),
    user_id       INTEGER NOT NULL REFERENCES users (id),
    voided        INTEGER NOT NULL DEFAULT 0 CHECK (voided IN (0, 1)),
    CHECK ((source = 'invoice') = (invoice_id IS NOT NULL))
) STRICT;
-- One check-in per membership per day.
CREATE UNIQUE INDEX one_checkin_a_day ON membership_uses (membership_id, used_on) WHERE source = 'checkin' AND voided = 0;

-- Appointment book (salon).
CREATE TABLE appointments (
    id           INTEGER PRIMARY KEY,
    customer_id  INTEGER NOT NULL REFERENCES customers (id),
    item_id      INTEGER REFERENCES items (id),
    staff_id     INTEGER REFERENCES users (id),
    starts_at    INTEGER NOT NULL,
    duration_min INTEGER NOT NULL CHECK (duration_min BETWEEN 5 AND 600),
    status       TEXT NOT NULL DEFAULT 'booked' CHECK (status IN ('booked', 'done', 'cancelled', 'no_show')),
    created_by   INTEGER NOT NULL REFERENCES users (id),
    created_at   INTEGER NOT NULL
) STRICT;
CREATE INDEX appointments_by_time ON appointments (starts_at);

-- Stock movements (boutique). The item's stock column is the running total.
CREATE TABLE stock_movements (
    id          INTEGER PRIMARY KEY,
    item_id     INTEGER NOT NULL REFERENCES items (id),
    variant     TEXT,
    change      INTEGER NOT NULL CHECK (change <> 0),
    reason      TEXT NOT NULL CHECK (reason IN ('sale', 'return', 'adjust')),
    invoice_id  INTEGER REFERENCES invoices (id),
    note        TEXT NOT NULL DEFAULT '' CHECK (length(note) <= 120),
    user_id     INTEGER NOT NULL REFERENCES users (id),
    at          INTEGER NOT NULL,
    CHECK ((reason = 'adjust') = (invoice_id IS NULL))
) STRICT;
CREATE TRIGGER stock_movements_immutable_u BEFORE UPDATE ON stock_movements
BEGIN
    SELECT RAISE(ABORT, 'stock history is immutable');
END;
CREATE TRIGGER stock_movements_immutable_d BEFORE DELETE ON stock_movements
BEGIN
    SELECT RAISE(ABORT, 'stock history is immutable');
END;

-- ---------------------------------------------------------------- messages
-- New transactional reminder kinds. `ref_id` points at the membership,
-- appointment or bill the reminder is about.

CREATE TABLE messages_new (
    id            INTEGER PRIMARY KEY,
    customer_id   INTEGER REFERENCES customers (id),
    to_e164       TEXT CHECK (to_e164 IS NULL OR to_e164 GLOB '+91[6-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]'),
    kind          TEXT NOT NULL CHECK (kind IN ('winback', 'birthday', 'anniversary', 'report',
                                                'renewal', 'appointment', 'followup', 'alteration')),
    category      TEXT NOT NULL CHECK (category IN ('marketing', 'transactional')),
    body          TEXT NOT NULL CHECK (length(body) BETWEEN 1 AND 1000),
    params_json   TEXT NOT NULL DEFAULT '[]' CHECK (length(params_json) <= 2000),
    offer_id      INTEGER REFERENCES offers (id),
    episode_id    INTEGER REFERENCES lapse_episodes (id),
    ref_id        INTEGER,
    due_on        TEXT NOT NULL,
    status        TEXT NOT NULL DEFAULT 'queued'
                  CHECK (status IN ('queued', 'opened', 'sent', 'skipped', 'failed', 'cancelled')),
    mode          TEXT CHECK (mode IN ('assisted', 'cloud')),
    attempts      INTEGER NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 10),
    next_try_at   INTEGER,
    error         TEXT CHECK (error IS NULL OR length(error) <= 300),
    provider_id   TEXT CHECK (provider_id IS NULL OR length(provider_id) <= 200),
    created_at    INTEGER NOT NULL,
    sent_at       INTEGER,
    sent_by       INTEGER REFERENCES users (id),
    CHECK ((category = 'marketing') = (kind IN ('winback', 'birthday', 'anniversary'))),
    CHECK (kind = 'report' OR customer_id IS NOT NULL),
    -- Reminders never carry offers.
    CHECK (category = 'marketing' OR offer_id IS NULL),
    CHECK (to_e164 IS NOT NULL OR (body = '(erased)' AND status IN ('sent', 'skipped', 'failed', 'cancelled')))
) STRICT;

INSERT INTO messages_new (id, customer_id, to_e164, kind, category, body, params_json, offer_id, episode_id,
                          due_on, status, mode, attempts, next_try_at, error, provider_id, created_at, sent_at, sent_by)
SELECT id, customer_id, to_e164, kind, category, body, params_json, offer_id, episode_id,
       due_on, status, mode, attempts, next_try_at, error, provider_id, created_at, sent_at, sent_by
FROM messages;
DROP TABLE messages;
ALTER TABLE messages_new RENAME TO messages;

CREATE INDEX messages_by_status ON messages (status, due_on);
CREATE INDEX messages_by_customer ON messages (customer_id, kind);
CREATE UNIQUE INDEX messages_once_a_day ON messages (customer_id, kind, due_on)
    WHERE kind IN ('birthday', 'anniversary');
CREATE UNIQUE INDEX report_once_a_day ON messages (kind, due_on) WHERE kind = 'report';
-- One reminder per thing per day.
CREATE UNIQUE INDEX reminder_once ON messages (kind, ref_id, due_on) WHERE ref_id IS NOT NULL;

CREATE TRIGGER messages_sent_immutable BEFORE UPDATE ON messages
WHEN OLD.status = 'sent'
     AND NOT (NEW.body = '(erased)' AND NEW.to_e164 IS NULL AND NEW.params_json = '[]'
              AND NEW.status = OLD.status AND NEW.kind = OLD.kind AND NEW.customer_id IS OLD.customer_id
              AND NEW.sent_at IS OLD.sent_at AND NEW.sent_by IS OLD.sent_by AND NEW.mode IS OLD.mode
              AND NEW.offer_id IS OLD.offer_id AND NEW.due_on = OLD.due_on)
BEGIN
    SELECT RAISE(ABORT, 'sent messages are immutable');
END;
CREATE TRIGGER messages_no_delete BEFORE DELETE ON messages
BEGIN
    SELECT RAISE(ABORT, 'messages cannot be deleted');
END;
CREATE TRIGGER messages_consent_gate BEFORE UPDATE OF status ON messages
WHEN NEW.status IN ('opened', 'sent') AND NEW.category = 'marketing'
     AND NOT EXISTS (SELECT 1 FROM customers c WHERE c.id = NEW.customer_id
                     AND c.marketing_consent = 1 AND c.opted_out_at IS NULL AND c.erased_at IS NULL)
BEGIN
    SELECT RAISE(ABORT, 'no marketing consent');
END;
CREATE TRIGGER messages_consent_gate_i BEFORE INSERT ON messages
WHEN NEW.category = 'marketing'
     AND NOT EXISTS (SELECT 1 FROM customers c WHERE c.id = NEW.customer_id
                     AND c.marketing_consent = 1 AND c.opted_out_at IS NULL AND c.erased_at IS NULL)
BEGIN
    SELECT RAISE(ABORT, 'no marketing consent');
END;
