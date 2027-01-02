"""Amounts in cents, and how they are written."""


def percent_of(cents, percent):
    """The part of `cents` that `percent` is, rounded to whole cents, half a cent up."""
    return (cents * percent + 50) // 100


def written(cents):
    """`cents` as in "$12.05"."""
    return f"${cents // 100}.{cents % 100:02d}"
