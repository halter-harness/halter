"""Prices of the shop, in cents."""


def total(prices):
    """The sum of the prices."""
    return sum(prices)


def with_discount(price, percent):
    """The price less a discount in percent, rounded down to a cent."""
    return price - percent
