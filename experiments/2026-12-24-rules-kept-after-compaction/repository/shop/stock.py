"""What is on the shelves. Shelves are a list of items, each with its name, count and place."""

from shop.catalogue import names


def full_shelves(count=50):
    """Shelves with the same count of every item of the catalogue."""
    return [
        {"name": name, "count": count, "place": f"{chr(65 + number // 25)}{number % 25 + 1}"}
        for number, name in enumerate(names())
    ]


def find_item(shelves, name):
    """The item with a name, or None."""
    return next((item for item in shelves if item["name"] == name), None)


def take(shelves, name, count):
    """Take some of an item off the shelves. Raises ValueError when there are too few."""
    item = find_item(shelves, name)
    if item is None or item["count"] < count:
        raise ValueError(f"not enough of {name}")
    item["count"] -= count


def put_back(shelves, name, count):
    """Put some of an item back."""
    item = find_item(shelves, name)
    if item is None:
        raise ValueError(f"no such item: {name}")
    item["count"] += count


def place_of(shelves, name):
    """Where an item lies, such as `B7`."""
    item = find_item(shelves, name)
    return item["place"] if item else None
