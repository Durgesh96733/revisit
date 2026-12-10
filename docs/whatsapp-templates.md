# WhatsApp message templates

Revisit can send messages in two ways (Settings → WhatsApp):

- **Assisted (default, free).** Revisit opens WhatsApp with the message
  already typed. A staff member presses Send. No Meta account needed. The
  message text comes from Settings → Bringing customers back, and you can
  edit it there.
- **Automatic (WhatsApp Business Platform / Cloud API).** Revisit sends the
  messages itself. Meta only allows **pre-approved templates** for messages
  a business starts, and **charges per message**. Revisit shows how many
  automatic messages were sent this month on the "About to lose" screen.

## Setting up automatic sending

1. In Meta's WhatsApp Manager, create each template below (category
   **Marketing**, except the weekly summary: **Utility**). Use the language
   you will enter in Revisit (for example `en`).
2. Wait for Meta to approve them.
3. In Revisit: Settings → WhatsApp → *Connect automatic sending*. Enter the
   phone number ID, WhatsApp Business Account ID, the template names and an
   access token. Revisit checks the token with Meta before saving it.
   - The token is stored in **Windows Credential Manager**, not in Revisit's
     database, backups or logs. After saving you only see its last 4
     characters.
4. Choose **Automatic**.

If Meta rejects the token later (expired or revoked), Revisit stops sending,
keeps the messages waiting, and shows what to fix.

## Placeholders

Revisit fills the template's numbered placeholders in this order:

| Placeholder | Value |
|---|---|
| `{{1}}` | Customer's name |
| `{{2}}` | Your business name |
| `{{3}}` | The offer, with its code (empty if no offer) |
| `{{4}}` | Offer valid until (e.g. "24 Dec"; empty if no offer) |

Values are inserted as plain text. New lines, links, WhatsApp formatting
(`*`, `_`, `~`) and hidden characters in names are removed first.

Every marketing template **must** end with an opt-out line. Revisit adds
"Reply STOP to stop offers." to assisted messages automatically; put the
same line in your Meta templates.

## Suggested templates

### Win-back (`winback_offer`), café / salon / boutique

> Hi {{1}}, we miss you at {{2}}! Here's {{3}} on your next visit, valid till {{4}}.
>
> Reply STOP to stop offers.

### Win-back (`winback_offer`), gym

> Hi {{1}}, we haven't seen you at {{2}} for a while. Come back this week: {{3}}, valid till {{4}}.
>
> Reply STOP to stop offers.

### Birthday (`birthday_wish`)

> Happy birthday, {{1}}! Wishing you a wonderful year from all of us at {{2}}. {{3}}
>
> Reply STOP to stop offers.

### Anniversary (`anniversary_wish`)

> Happy anniversary, {{1}}! Warm wishes from all of us at {{2}}. {{3}}
>
> Reply STOP to stop offers.

### Weekly summary to the owner (`weekly_summary`, Utility; optional)

> Your weekly Revisit summary is ready. Open Revisit → About to lose to see it.

### Clinics

Clinics get no win-back offers. Birthday wishes may be sent, but **never**
mention a condition, treatment, medicine, test or appointment reason. Use a
plain greeting only:

> Happy birthday, {{1}}! Warm wishes from {{2}}.
>
> Reply STOP to stop messages.

## Rules Revisit enforces (both modes)

- Only customers who agreed to messages (and haven't opted out) are messaged.
  The consent wording, time and staff member are recorded.
- At most 1 win-back per customer per 30 days, and at most 2 per absence.
  After that the customer is marked "lapsed" and not messaged again until
  they come back.
- No messages during quiet hours (default 8 pm to 10 am IST).
- At most 50 marketing messages a day (you can change this), to protect your
  number's quality rating with WhatsApp.
- Opting out is one click on the customer's profile and is permanent until
  the customer agrees again.
- Offers are single-use, valid only for that customer's number, and expire.
