"""Prices of parcels."""

from zones import zone

PRICES = {1: 695, 2: 995, 3: 1895}


def price(country: str, grams: int) -> int:
    """The cents to send a parcel of `grams` to `country`. Each kilo after the second adds 150."""
    extra_kilos = max(0, (grams - 1) // 1000 - 1)
    return PRICES[zone(country)] + 150 * extra_kilos
