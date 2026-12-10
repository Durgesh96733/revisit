# Revisit Salon — user guide

This guide is for the person who runs the counter and for the owner. It uses
the words you'll see on screen. *(Screenshots are from the Salon edition; your
screens look the same with your business's words.)*

**Contents:** [Install](#install) · [First-time setup](#first-time-setup) ·
[Making a bill](#making-a-bill) · [Clients and WhatsApp](#clients-and-whatsapp) ·
[Salon extras](#salon-extras) · [Day end and reports](#day-end-and-reports) ·
[GST](#gst) · [Backups](#backups--keep-your-data-safe) ·
[New computer](#moving-to-a-new-computer) · [Updates](#updates) ·
[Staff and PINs](#staff-pins-and-safety) · [Uninstall](#uninstall)

## Install

1. Download **Revisit-Salon-Setup.exe** from the download page and check it
   (see "Verify your download" in the README).
2. Double-click it. No admin password is needed; it installs for your Windows
   user only.
3. If Windows shows "Windows protected your PC", click **More info → Run
   anyway** (only after checking the download — the installer isn't
   code-signed yet).

## First-time setup

The setup has 5 short steps with a **Back** button:

1. **What you sell** — common services are already ticked. Untick what you
   don't sell and fix prices. You can paste a list or use a CSV file too.
2. **Business details** — name, address, phone, bill number prefix (like
   `INV`), and whether you're GST-registered (with your GSTIN).
3. **Bills & payments** — Cash/UPI/Card, your UPI ID (for the QR code on
   screen), printer paper size.
4. **WhatsApp** — optional; you can switch it on later.
5. **Owner PIN and Recovery Key** — choose a PIN (6+ digits, not 123456 or a
   birth year). Then you get a **Recovery Key** like `ABCD-EFGH-…`.
   **Write it down or print it and keep it away from the shop computer.** It's
   the only way to reset a forgotten PIN or restore your data on a new
   computer. Nobody — not even the makers of Revisit — can recover it.

## Making a bill

1. Tap a service (or type its name and press **Enter**). Use **+ / −** for
   quantity, **+ Discount** for a discount.
2. Type the client's 10-digit mobile number. Revisit shows their visit number,
   last visit, and any reward or offer they've earned. New client? Add their
   name; tick WhatsApp consent **only if they agree**.
3. Choose **Cash**, **UPI** (shows a QR code with the amount) or **Card**, then
   **Save bill** (or press **F9**). Print it, or save as PDF with
   "Microsoft Print to PDF".
4. **Hold** (F8) keeps an unfinished bill to continue later.
5. A wrong bill can't be edited — the owner or a manager cancels it (a
   **credit note** is made) and you bill again.

Large discounts need an owner or manager PIN. Staff can only see today's bills.

## Clients and WhatsApp

- **Clients** shows everyone, with filters (regular, at risk, lapsed,
  birthdays). Open a client to see visits, offers and their consent record.
- **About to lose** lists regulars who have stopped coming, with a ready
  WhatsApp message and a small offer. Press **Send on WhatsApp**: WhatsApp
  opens with the message typed — you press send — then tell Revisit whether it
  went.
- Only clients who agreed get offers and greetings. If someone says stop, open
  them and press **Stop messages** — one click.
- **Duplicates:** if one person ended up with two numbers, the owner can merge
  them: **Clients → Find possible duplicates**, or open the client and use
  **Merge a duplicate into this record**. Bills stay as they are and still count.

## Salon extras

- **Who did the service:** on each line, pick the staff member under **Served by**. Reports then show sales per stylist.
- **Appointments:** open **Appointments**, type the client's number, pick a service, a staff member and a time, then **Book**. Two bookings for the same person at the same time aren't allowed. If the client agreed to WhatsApp messages, a reminder is prepared the day before. Mark each one **Done**, **Didn't come** or **Cancel**.
- **Packages (prepaid sessions):** in Catalog, make an item of type **Package**, choose which service it covers, the number of sessions and how many days it's valid. When a client with a package comes, tick **Use (package name)** on that service — it's billed at ₹0 and one session is used.

![Appointment book](img/appointments.png)

## Day end and reports

- **Day end** shows today's sales, refunds, payment modes and discounts.
  Count the cash drawer and save the count once.
- **Reports** (owner and manager): today's tiles, sales by day/item/staff,
  payment modes, discounts, GST by rate, and more. Save as Excel or CSV, or
  print. Only the owner can export the full client list.

![Reports](img/reports.png)

## GST

Only if you're GST-registered:

- Every service needs an **HSN/SAC code** (Catalog shows which are missing and
  suggests common codes). Bills print as a full **Tax Invoice**.
- For a business client who needs a GST bill, tick **GST bill for a business**
  and type their GSTIN, name and address. Revisit works out the place of
  supply and IGST or CGST+SGST by itself.
- **GST** menu: choose the month or quarter, fix anything listed in red, then
  save the **GSTR-1 file** for the portal and the **Accountant pack**. After
  you've filed, press **Mark as filed**.
- Registered (or deregistered) partway through the year? The owner changes it
  in **Settings → Tax** from a date; old bills keep their numbers.

![GST bill for a business](img/billing-gst-business.png)
![Tax invoice](img/tax-invoice.png)

## Backups — keep your data safe

Your data lives only on this computer. **Choose a backup folder on day one**:

1. Plug in a USB drive, or use your OneDrive/Google Drive folder.
2. **Settings → Backups & updates → Choose backup folder**.
3. Revisit then saves an encrypted backup once a day, keeps the last 30, and
   warns you if the last backup is more than 3 days old.

Press **Back up now** before anything risky (like Windows repairs). Backups
open only with your Recovery Key, so a lost USB drive doesn't expose your
clients' details.

![Backups](img/backups.png)

## Moving to a new computer

1. Install the same **Revisit Salon** on the new computer.
2. On the first screen, click **Moving from another computer? Restore a
   backup**.
3. Choose your latest backup file (`.rvbk`), type your Recovery Key, check what
   it shows (date, number of bills), and press **Restore this backup**.
4. Sign in with the PINs you used before. Re-enter your WhatsApp token if you
   used automatic sending (it's never put in backups).

If Revisit ever says your data file is damaged, use the same **Restore from a
backup** button on that screen. The damaged file is kept, not deleted.

Restoring an **older** backup on the same computer removes bills made after
it from Revisit. Revisit tells you how many first and asks you to confirm.
Bill numbers already used are never given out again, and customers who were
erased or said "stop" stay that way.

## Updates

When a new version is out, the owner sees a note. Go to **Settings → Backups
& updates**, and press **Back up and install** when the counter is quiet.
Revisit backs up first, installs, and restarts. Updates are signed; Revisit
refuses anything not signed by us, and a Salon install only takes Salon
updates.

## Staff, PINs and safety

- **Settings → Staff & roles**: add staff (counter only) or managers
  (catalog, reports, cancelling bills). Everyone has their own PIN.
- Revisit locks itself after a few idle minutes, when Windows is locked, and
  when the computer sleeps. Sign in again with your PIN.
- **Forgot the owner PIN?** On the sign-in screen click **Owner forgot PIN?**
  and enter the Recovery Key.
- Keep Windows updated and use a Windows password.
- Once a month, plug in your backup drive and use **Settings → Security →
  Compare with a backup** with an older backup. It confirms that no saved
  bill or activity-log entry has been changed since. Keep that drive
  unplugged the rest of the time.

## Uninstall

Windows **Settings → Apps → Revisit Salon → Uninstall**. The uninstaller
asks whether to **delete the application data**. Leave it unticked to keep
your data for a reinstall. Tick it only if you have a backup: your bills must
be kept for the years GST law requires (8 is common — check with your
accountant).
