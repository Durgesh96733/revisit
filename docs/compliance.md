# Compliance notes

Revisit helps a business keep customer records and send messages
responsibly. **It does not make your business "compliant" by itself.** Laws
and their rules change; confirm the specifics with a professional
(accountant, lawyer) for your business.

## Laws that are likely to apply

- **Digital Personal Data Protection Act, 2023 (DPDP Act)** and its rules:
  collecting and using customers' personal data (name, mobile number,
  birthday) for a clear purpose, with consent, and honouring requests to
  stop or erase.
- **GST law**: invoice contents and numbering, and keeping tax records
  (invoices, credit notes) for the period the law requires.
- **WhatsApp Business policies** (for both sending modes): only message
  people who agreed, make opting out easy, use approved templates for
  business-started automatic messages.

## What Revisit does to support you

| Need | What the app does |
|---|---|
| Consent | Marketing consent is unticked by default. When a customer agrees, Revisit stores the exact wording (versioned), the time and the staff member. Every change is kept in a consent record on the customer's profile. |
| Purpose and minimal data | Only mobile number and name are required. Birthday, birth year and anniversary are optional. Clinics: notes say "no health details", and messages never include health information. |
| Opting out | Staff can stop messages from the profile in one click. All waiting marketing messages for that customer are cancelled. Messages end with "Reply STOP to stop offers." |
| Not spamming | Consent check, 1 win-back per 30 days, at most 2 per absence, quiet hours, a daily cap. Enforced in the app's core and by the database, not just the screen. |
| Erasure requests | Owner-only "Erase customer" removes name, number, birthday, anniversary, notes and message text. Bill amounts stay, without a name, for tax records. Logged. |
| Security | The database is encrypted (SQLCipher) with a key protected by Windows. Staff accounts have limited rights. Sensitive actions need the owner's PIN. A tamper-evident activity log is kept. |
| Tax records | Saved bills and credit notes can't be edited or deleted; numbering has no gaps. |
| GST invoices | Tax invoices carry the fields GST invoice rules list (supplier and buyer GSTIN, place of supply, HSN/SAC, rate, CGST/SGST or IGST per line, totals by rate, amount in words, reverse-charge line, signatory). Composition businesses get a Bill of Supply with the required statement. |
| GST status changes | Owner-only with the PIN, from a date that can't be before the last bill, with a new bill-number prefix. Old bills keep the registration they were issued under. |
| GST returns | Revisit prepares GSTR-1 (JSON for the portal + Excel), a GSTR-3B helper, registers and an accountant pack. It **does not file** returns and doesn't make e-invoices (IRN/QR). Check every file before uploading; the JSON format follows the GST offline tool and must be re-checked when the portal changes. |
| Filed periods | After you mark a period as filed, no bill can be dated in it. Refunds for its bills go into the current period. |
| Retention period | Tax records are kept. A configurable retention period (default 8 years) for tax records arrives with backups (Phase 6). Confirm the required period with your accountant. |

## Your responsibilities

- Tell customers what you collect and why. A printable notice is in
  [`privacy-notice.md`](privacy-notice.md): print it and display it at the
  counter.
- Ask for consent honestly: read the wording to the customer, and only tick
  the box if they agree.
- Act on requests to stop or to erase data promptly.
- Keep Windows updated, use a Windows password, and don't share PINs.
- If you use automatic sending, follow Meta's WhatsApp Business policies and
  pay Meta's per-message charges.
