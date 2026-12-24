"""Orders. A book is a dict with the shelves and a list of orders."""

from shop.prices import price_of_many
from shop.stock import find_item, put_back, take


def new_book(shelves):
    """A book with no orders yet."""
    return {"shelves": shelves, "orders": []}


def place(book, customer, items):
    """Add an order for `items`, a dict of names and counts, and take them off the shelves."""
    for name, count in items.items():
        item = find_item(book["shelves"], name)
        if item is None or item["count"] < count:
            raise ValueError(f"not enough of {name}")
    for name, count in items.items():
        take(book["shelves"], name, count)
    order = {"number": len(book["orders"]) + 1, "customer": customer, "items": dict(items)}
    order["state"] = "placed"
    book["orders"].append(order)
    return order


def total_of(order):
    """What an order costs, in cents."""
    return sum(price_of_many(name, count) for name, count in order["items"].items())


def cancel(book, number):
    """Cancel an order and put its items back. Cancelling it again changes nothing."""
    order = book["orders"][number - 1]
    if order["state"] == "cancelled":
        return order
    for name, count in order["items"].items():
        put_back(book["shelves"], name, count)
    order["state"] = "cancelled"
    return order


def open_orders(book):
    """The orders that are not cancelled."""
    return [order for order in book["orders"] if order["state"] != "cancelled"]
