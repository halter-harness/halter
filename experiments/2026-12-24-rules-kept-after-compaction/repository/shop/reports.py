"""Reports about the orders."""

from shop.orders import open_orders, total_of
from shop.prices import as_text


def takings(book):
    """What all the open orders cost together, in cents."""
    return sum(total_of(order) for order in open_orders(book))


def takings_line(book):
    """The takings as one line for a person."""
    count = len(open_orders(book))
    return f"{count} orders, {as_text(takings(book))}"


def best_customer(book):
    """The customer whose open orders cost most, or None without any."""
    spent = {}
    for order in open_orders(book):
        spent[order["customer"]] = spent.get(order["customer"], 0) + total_of(order)
    return max(spent, key=spent.get) if spent else None
