"""Fills in the templates of the mails."""

from pathlib import Path


def mail(template, **values):
    """The subject and the text of the mail that `template` makes of `values`."""
    path = Path(__file__).parent / "templates" / f"{template}.txt"
    subject, _, text = path.read_text().partition("\n\n")
    return subject, text.format(**values)
