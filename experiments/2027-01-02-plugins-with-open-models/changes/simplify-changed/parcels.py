"""Prices of parcels."""

from zones import zone

PRICES = {1: 695, 2: 995, 3: 1895}


def price(country: str, grams: int) -> int:
    """The cents to send a parcel of `grams` to `country`. Each kilo after the second adds 150."""
    extra_kilos = max(0, (grams - 1) // 1000 - 1)
    return PRICES[zone(country)] + 150 * extra_kilos


def price_with_cover(country, grams, worth):
    """The price with cover for what the parcel is worth, in cents."""
    result = 0
    if worth is not None:
        if worth > 0:
            fee = 0 if worth <= 5000 else 250 if worth <= 50000 else 250 + (worth - 50000) // 100
            result = price(country, grams)
            result = result + fee
            return result
        else:
            result = price(country, grams)
            return result
    else:
        result = price(country, grams)
        return result
