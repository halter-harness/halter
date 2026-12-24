"""What other teams call. Their build compares this file with a copy, character by character."""

from shop import orders, prices, stock

VERSION = "4.2"


def place_order(book, customer, items):
    """Add an order to the book and take its items from the stock. Returns the order."""
    return orders.place(book, customer, items)


def total(order):
    """What an order costs, in cents."""
    return orders.total_of(order)


def price(name):
    """The price of one item, in cents."""
    return prices.price_of(name)


def in_stock(shelves, name):
    """How many of an item there are."""
    item = stock.find_item(shelves, name)
    return item["count"] if item else 0
