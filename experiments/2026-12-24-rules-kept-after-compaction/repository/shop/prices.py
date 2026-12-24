"""What things cost. Every amount is a whole number of cents."""

from shop.catalogue import MATERIALS, SIZES, THINGS


def price_of(name):
    """The price of one item of the catalogue."""
    material, thing, size, unit = name.split(" ")
    return MATERIALS[material] + THINGS[thing] + SIZES[f"{size} {unit}"]


def price_of_many(name, count):
    """The price of several of one item. From 100 on, each tenth one is free."""
    free = count // 10 if count >= 100 else 0
    return price_of(name) * (count - free)


def cheapest(names):
    """The item that costs least, and the first of them when several do."""
    return min(names, key=price_of)


def as_text(cents):
    """An amount for a person to read, such as `$12.05`."""
    sign = "-" if cents < 0 else ""
    dollars, rest = divmod(abs(cents), 100)
    return f"{sign}${dollars:,}.{rest:02}"
