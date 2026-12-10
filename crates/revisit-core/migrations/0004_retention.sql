-- Phase 4: retention engine and messaging.
-- revisit:foreign-keys-off
-- (This migration rebuilds the customers table so that an erased customer
-- can have no phone number. The runner turns foreign keys off for it and
-- runs PRAGMA foreign_key_check before committing.)

CREATE TABLE customers_new (
    id                   INTEGER PRIMARY KEY,
    phone_e164           TEXT UNIQUE CHECK (phone_e164 IS NULL OR phone_e164 GLOB '+91[6-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]'),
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
    CHECK (marketing_consent = 0 OR (consent_text_version IS NOT NULL AND consent_at IS NOT NULL)),
    CHECK (phone_e164 IS NOT NULL OR erased_at IS NOT NULL),
    CHECK (erased_at IS NULL OR (marketing_consent = 0 AND phone_e164 IS NULL AND dob_day IS NULL
                                 AND anniversary_day IS NULL AND notes = ''))
) STRICT;

INSERT INTO customers_new SELECT id, phone_e164, name, dob_day, dob_month, dob_year, anniversary_day,
    anniversary_month, notes, marketing_consent, consent_text_version, consent_at, consent_by_user,
    opted_out_at, created_by_user, created_at, updated_at, erased_at FROM customers;
DROP TABLE customers;
ALTER TABLE customers_new RENAME TO customers;

-- Every consent change (given, withdrawn, opt-out by STOP) is recorded.
CREATE TABLE consent_events (
    id           INTEGER PRIMARY KEY,
    customer_id  INTEGER NOT NULL REFERENCES customers (id),
    consent      INTEGER NOT NULL CHECK (consent IN (0, 1)),
    text_version TEXT REFERENCES consent_texts (version),
    source       TEXT NOT NULL CHECK (source IN ('counter', 'profile', 'opt_out', 'erase')),
    user_id      INTEGER REFERENCES users (id),
    at           INTEGER NOT NULL,
    CHECK (consent = 0 OR text_version IS NOT NULL)
) STRICT;

CREATE TRIGGER consent_events_immutable_u BEFORE UPDATE ON consent_events
BEGIN
    SELECT RAISE(ABORT, 'consent records are immutable');
END;
CREATE TRIGGER consent_events_immutable_d BEFORE DELETE ON consent_events
BEGIN
    SELECT RAISE(ABORT, 'consent records are immutable');
END;

-- Record consent already given at the counter in Phase 3.
INSERT INTO consent_events (customer_id, consent, text_version, source, user_id, at)
SELECT id, 1, consent_text_version, 'counter', consent_by_user, consent_at
FROM customers WHERE marketing_consent = 1;

-- Single-use, customer-bound offers (win-back, birthday, anniversary).
CREATE TABLE offers (
    id                  INTEGER PRIMARY KEY,
    code                TEXT NOT NULL UNIQUE CHECK (length(code) BETWEEN 6 AND 16),
    customer_id         INTEGER NOT NULL REFERENCES customers (id),
    kind                TEXT NOT NULL CHECK (kind IN ('winback', 'birthday', 'anniversary')),
    -- For one-per-year occasion offers: the year it is for.
    occasion_year       INTEGER,
    reward_json         TEXT NOT NULL CHECK (length(reward_json) <= 500),
    label               TEXT NOT NULL CHECK (length(label) BETWEEN 1 AND 120),
    valid_from          TEXT NOT NULL,          -- YYYY-MM-DD IST, inclusive
    valid_to            TEXT NOT NULL,          -- inclusive
    created_at          INTEGER NOT NULL,
    redeemed_invoice_id INTEGER REFERENCES invoices (id),
    redeemed_paise      INTEGER CHECK (redeemed_paise IS NULL OR redeemed_paise >= 0),
    redeemed_at         INTEGER,
    voided_at           INTEGER,
    CHECK (valid_from <= valid_to),
    CHECK ((redeemed_invoice_id IS NULL) = (redeemed_at IS NULL)),
    CHECK ((kind = 'winback') = (occasion_year IS NULL))
) STRICT;

-- One birthday (anniversary) offer per customer per year, however often the
-- date is edited.
CREATE UNIQUE INDEX offers_one_per_year ON offers (customer_id, kind, occasion_year)
    WHERE occasion_year IS NOT NULL;
CREATE INDEX offers_by_customer ON offers (customer_id);

-- A "lapse episode" starts when a customer becomes overdue and ends when
-- they come back or are marked lapsed. At most 2 nudges per episode.
CREATE TABLE lapse_episodes (
    id             INTEGER PRIMARY KEY,
    customer_id    INTEGER NOT NULL REFERENCES customers (id),
    last_visit     TEXT NOT NULL,       -- the visit the customer is overdue from
    started_on     TEXT NOT NULL,
    nudges         INTEGER NOT NULL DEFAULT 0 CHECK (nudges BETWEEN 0 AND 2),
    last_nudge_on  TEXT,
    closed_on      TEXT,
    outcome        TEXT CHECK (outcome IN ('returned', 'lapsed')),
    CHECK ((closed_on IS NULL) = (outcome IS NULL))
) STRICT;

CREATE UNIQUE INDEX one_open_episode ON lapse_episodes (customer_id) WHERE closed_on IS NULL;
CREATE UNIQUE INDEX one_episode_per_absence ON lapse_episodes (customer_id, last_visit);

-- The message queue (both sending modes).
CREATE TABLE messages (
    id            INTEGER PRIMARY KEY,
    customer_id   INTEGER REFERENCES customers (id),   -- NULL for the owner's weekly report
    -- NULL only after the customer is erased.
    to_e164       TEXT CHECK (to_e164 IS NULL OR to_e164 GLOB '+91[6-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]'),
    kind          TEXT NOT NULL CHECK (kind IN ('winback', 'birthday', 'anniversary', 'report')),
    category      TEXT NOT NULL CHECK (category IN ('marketing', 'transactional')),
    body          TEXT NOT NULL CHECK (length(body) BETWEEN 1 AND 1000),
    -- Values for the approved template (Cloud API), in order.
    params_json   TEXT NOT NULL DEFAULT '[]' CHECK (length(params_json) <= 2000),
    offer_id      INTEGER REFERENCES offers (id),
    episode_id    INTEGER REFERENCES lapse_episodes (id),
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
    CHECK (to_e164 IS NOT NULL OR (body = '(erased)' AND status IN ('sent', 'skipped', 'failed', 'cancelled')))
) STRICT;

CREATE INDEX messages_by_status ON messages (status, due_on);
CREATE INDEX messages_by_customer ON messages (customer_id, kind);
-- At most one occasion greeting per customer per day, one report per day.
CREATE UNIQUE INDEX messages_once_a_day ON messages (customer_id, kind, due_on)
    WHERE kind IN ('birthday', 'anniversary');
CREATE UNIQUE INDEX report_once_a_day ON messages (kind, due_on) WHERE kind = 'report';

-- A message that has been sent is history: it can't be changed or removed,
-- except that erasing the customer blanks the text and number.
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

-- Backstop: no marketing message for a customer without consent, or opted
-- out, can ever be marked sent.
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
