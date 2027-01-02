# Mail

Sends the mails of the booking API.

- `python3 -m unittest discover packages/mail` runs its tests.
- A template is a text file in `packages/mail/templates/`. Its first line is the subject.
- `MAIL_DRY_RUN=1` writes mails to `outbox/` and sends none. Use it in every test.
