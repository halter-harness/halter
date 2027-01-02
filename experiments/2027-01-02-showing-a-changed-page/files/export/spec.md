# Export of invoices

Customers ask us for their invoices as a file that their accountant can open. Today support makes it by
hand.

- An admin can export the invoices of any range of dates from the billing page. Nobody else can.
- The file is CSV with a semicolon between the fields, since most of our customers have a comma in their
  amounts.
- An export of up to 100,000 invoices works. A large one is made in the background, and the admin gets
  an email with a link when it is ready.
- The link works for 30 days. Then the file is deleted.
- Each export is written to the audit log, with who asked for it and for which dates.
- The export of a customer never holds an invoice of another one.

Open: whether credit notes belong in the file.
