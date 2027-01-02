# Plan for the export of invoices

1. Add the page with the range of dates, for admins alone.
2. Write the file as CSV with a semicolon between the fields. Up to 100,000 invoices.
3. Make a large one in the background and send a link by email. The link works for 30 days.
4. Write each export to the audit log.

## Before the release

- Check that no export holds an invoice of another customer.
- Check that a file is gone after its 30 days.
