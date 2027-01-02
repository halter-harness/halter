"""The zone that a country is in."""


def zone(country: str) -> int:
    """1 for home, 2 for the neighbours and 3 for all others."""
    return 1 if country == "NL" else 2 if country in ("BE", "DE") else 3
